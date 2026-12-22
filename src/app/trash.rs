use std::{collections::HashMap, io::ErrorKind};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, QueryOrder, TransactionTrait, prelude::*, sea_query::Query,
};
use serde::Serialize;
use tokio::fs;

use super::{
    Corg, Error,
    kept::received_quantity,
    price_adjustments,
    products::{self, Product},
    purchases::{self, Purchase, PurchaseSummary, load_purchase},
    returns::{self, Return, ReturnSummary, load_return, lock_purchase},
};
use crate::db::{
    document, match_before_trash, product, purchase, purchase_line, return_line,
    returns as return_table,
};

/// How long a deleted purchase or return stays in Trash before it is
/// permanently removed.
pub const TIME_IN_TRASH: TimeDelta = TimeDelta::days(30);

const LOOK_IN_TRASH_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// What is in Trash, soonest to be permanently removed first.
#[derive(Serialize)]
pub struct Trash {
    pub purchases: Vec<DeletedPurchase>,
    pub returns: Vec<DeletedReturn>,
}

/// A purchase in Trash.
#[derive(Serialize)]
pub struct DeletedPurchase {
    #[serde(flatten)]
    pub purchase: PurchaseSummary,
    #[serde(serialize_with = "as_text")]
    pub deleted_at: DateTime<Utc>,
    /// Until then it can be restored.
    #[serde(serialize_with = "as_text")]
    pub permanently_removed_at: DateTime<Utc>,
}

/// A return in Trash.
#[derive(Serialize)]
pub struct DeletedReturn {
    #[serde(flatten)]
    pub a_return: ReturnSummary,
    #[serde(serialize_with = "as_text")]
    pub deleted_at: DateTime<Utc>,
    /// Until then it can be restored.
    #[serde(serialize_with = "as_text")]
    pub permanently_removed_at: DateTime<Utc>,
}

/// A purchase that is back from Trash.
#[derive(Serialize)]
pub struct RestoredPurchase {
    pub purchase: Purchase,
    /// The return lines that were matched to it and are now Unmatched.
    pub matches_not_restored: Vec<MatchNotRestored>,
}

/// A return that is back from Trash.
#[derive(Serialize)]
pub struct RestoredReturn {
    #[serde(rename = "return")]
    pub a_return: Return,
    /// Its lines that were matched and are now Unmatched.
    pub matches_not_restored: Vec<MatchNotRestored>,
}

/// A return line whose confirmed match did not come back with what was
/// restored, so it is Unmatched.
#[derive(Serialize)]
pub struct MatchNotRestored {
    pub return_id: i32,
    pub return_line_id: i32,
    pub product: Product,
    pub quantity: i32,
    /// Why the match is no longer valid.
    pub reason: String,
}

/// What became of a match remembered from before Trash.
enum Remembered {
    Valid(purchase_line::Model),
    /// Its purchase is still in Trash.
    Waiting,
    NoLongerValid(String),
}

/// A moment as the API gives it, like `2026-01-31T12:00:00Z`.
fn as_text<S: serde::Serializer>(time: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&time.to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn not_in_trash(what: &'static str) -> Error {
    Error::NotFound(what)
}

impl Corg {
    /// Moves a purchase to Trash, where nothing on it counts.
    ///
    /// Return lines with a confirmed match to it become Unmatched. That is
    /// refused until the person has been warned and says so with `unmatch`.
    pub async fn delete_purchase(&self, id: i32, unmatch: bool) -> Result<DeletedPurchase, Error> {
        let now = self.clock.now();
        let transaction = self.db.begin().await?;
        // Nobody matches a return line to this purchase while it is deleted.
        if !lock_purchase(&transaction, id).await? {
            return Err(Error::NotFound("purchase"));
        }
        let purchase = purchase::Entity::find_by_id(id)
            .filter(purchase::Column::DeletedAt.is_null())
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        let lines = lines_of_purchase(&transaction, id).await?;
        let matched = return_line::Entity::find()
            .filter(return_line::Column::PurchaseLineId.is_in(lines))
            .all(&transaction)
            .await?;
        if !matched.is_empty() && !unmatch {
            return Err(Error::ConfirmedMatches {
                return_lines: matched.len(),
            });
        }
        for line in matched {
            remember_match(&transaction, line).await?;
        }
        let mut purchase: purchase::ActiveModel = purchase.into();
        purchase.deleted_at = Set(Some(now));
        let purchase = purchase.update(&transaction).await?;
        let deleted = deleted_purchases(&transaction, vec![purchase]).await?;
        transaction.commit().await?;
        deleted
            .into_iter()
            .next()
            .ok_or(Error::NotFound("purchase"))
    }

    /// Moves a return to Trash. Its confirmed matches no longer count, so
    /// its goods are Kept again.
    pub async fn delete_return(&self, id: i32) -> Result<DeletedReturn, Error> {
        let now = self.clock.now();
        let transaction = self.db.begin().await?;
        if !lock_return(&transaction, id).await? {
            return Err(Error::NotFound("return"));
        }
        let a_return = return_table::Entity::find_by_id(id)
            .filter(return_table::Column::DeletedAt.is_null())
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("return"))?;
        let matched = return_line::Entity::find()
            .filter(return_line::Column::ReturnId.eq(id))
            .filter(return_line::Column::PurchaseLineId.is_not_null())
            .all(&transaction)
            .await?;
        for line in matched {
            remember_match(&transaction, line).await?;
        }
        let mut a_return: return_table::ActiveModel = a_return.into();
        a_return.deleted_at = Set(Some(now));
        let a_return = a_return.update(&transaction).await?;
        let deleted = deleted_returns(&transaction, vec![a_return]).await?;
        transaction.commit().await?;
        deleted.into_iter().next().ok_or(Error::NotFound("return"))
    }

    /// What is in Trash and when each will be permanently removed.
    pub async fn trash(&self) -> Result<Trash, Error> {
        self.remove_expired_from_trash().await?;
        let cutoff = self.clock.now() - TIME_IN_TRASH;
        let purchases = purchase::Entity::find()
            .filter(purchase::Column::DeletedAt.gt(cutoff))
            .order_by_asc(purchase::Column::DeletedAt)
            .order_by_asc(purchase::Column::Id)
            .all(&self.db)
            .await?;
        let returns = return_table::Entity::find()
            .filter(return_table::Column::DeletedAt.gt(cutoff))
            .order_by_asc(return_table::Column::DeletedAt)
            .order_by_asc(return_table::Column::Id)
            .all(&self.db)
            .await?;
        Ok(Trash {
            purchases: deleted_purchases(&self.db, purchases).await?,
            returns: deleted_returns(&self.db, returns).await?,
        })
    }

    /// Brings a purchase back from Trash with its documents, so that it
    /// counts again. The matches that return lines had to it come back if
    /// they are still valid. The others stay Unmatched and are reported.
    pub async fn restore_purchase(&self, id: i32) -> Result<RestoredPurchase, Error> {
        self.remove_expired_from_trash().await?;
        let cutoff = self.clock.now() - TIME_IN_TRASH;
        let transaction = self.db.begin().await?;
        if !lock_purchase(&transaction, id).await? {
            return Err(not_in_trash("purchase in Trash"));
        }
        let purchase = purchase::Entity::find_by_id(id)
            .filter(purchase::Column::DeletedAt.gt(cutoff))
            .one(&transaction)
            .await?
            .ok_or(not_in_trash("purchase in Trash"))?;
        let mut purchase: purchase::ActiveModel = purchase.into();
        purchase.deleted_at = Set(None);
        purchase.update(&transaction).await?;
        let lines = lines_of_purchase(&transaction, id).await?;
        let remembered = match_before_trash::Entity::find()
            .filter(match_before_trash::Column::PurchaseLineId.is_in(lines))
            .order_by_asc(match_before_trash::Column::Id)
            .all(&transaction)
            .await?;
        let matches_not_restored = bring_back_matches(&transaction, remembered).await?;
        let purchase = load_purchase(&transaction, id).await?;
        transaction.commit().await?;
        Ok(RestoredPurchase {
            purchase,
            matches_not_restored,
        })
    }

    /// Brings a return back from Trash with its documents. Its confirmed
    /// matches come back if they are still valid. The others stay Unmatched
    /// and are reported.
    pub async fn restore_return(&self, id: i32) -> Result<RestoredReturn, Error> {
        // A match to a purchase that should be gone by now is not waited for.
        self.remove_expired_from_trash().await?;
        let cutoff = self.clock.now() - TIME_IN_TRASH;
        let transaction = self.db.begin().await?;
        if !lock_return(&transaction, id).await? {
            return Err(not_in_trash("return in Trash"));
        }
        let a_return = return_table::Entity::find_by_id(id)
            .filter(return_table::Column::DeletedAt.gt(cutoff))
            .one(&transaction)
            .await?
            .ok_or(not_in_trash("return in Trash"))?;
        let mut a_return: return_table::ActiveModel = a_return.into();
        a_return.deleted_at = Set(None);
        a_return.update(&transaction).await?;
        let lines: Vec<i32> = return_line::Entity::find()
            .filter(return_line::Column::ReturnId.eq(id))
            .all(&transaction)
            .await?
            .into_iter()
            .map(|line| line.id)
            .collect();
        let remembered = match_before_trash::Entity::find()
            .filter(match_before_trash::Column::ReturnLineId.is_in(lines))
            .order_by_asc(match_before_trash::Column::Id)
            .all(&transaction)
            .await?;
        // Whoever else is matching to these purchases waits until the
        // matches that come back are decided.
        let purchase_lines = remembered.iter().filter_map(|was| was.purchase_line_id);
        lock_purchases_of_lines(&transaction, purchase_lines).await?;
        let matches_not_restored = bring_back_matches(&transaction, remembered).await?;
        let a_return = load_return(&transaction, id).await?;
        transaction.commit().await?;
        Ok(RestoredReturn {
            a_return,
            matches_not_restored,
        })
    }

    /// Permanently removes every purchase and return that has been in Trash
    /// for 30 days, with its documents. Corg does this when it starts, from
    /// time to time while it runs, and before it shows Trash or imports, so
    /// it does not matter whether Corg was running when the 30 days ended.
    pub async fn remove_expired_from_trash(&self) -> Result<(), Error> {
        let cutoff = self.clock.now() - TIME_IN_TRASH;
        let purchases = purchase::Entity::find()
            .filter(purchase::Column::DeletedAt.lte(cutoff))
            .all(&self.db)
            .await?;
        for purchase in purchases {
            self.remove_purchase_permanently(purchase.id, cutoff)
                .await?;
        }
        let returns = return_table::Entity::find()
            .filter(return_table::Column::DeletedAt.lte(cutoff))
            .all(&self.db)
            .await?;
        for a_return in returns {
            self.remove_return_permanently(a_return.id, cutoff).await?;
        }
        Ok(())
    }

    /// Looks every hour for what has been in Trash for 30 days, for as long
    /// as Corg runs.
    pub async fn keep_trash_emptied(self) {
        loop {
            tokio::time::sleep(LOOK_IN_TRASH_EVERY).await;
            if let Err(error) = self.remove_expired_from_trash().await {
                tracing::error!("could not permanently remove what was in Trash: {error}");
            }
        }
    }

    async fn remove_purchase_permanently(
        &self,
        id: i32,
        cutoff: DateTime<Utc>,
    ) -> Result<(), Error> {
        let transaction = self.db.begin().await?;
        if !lock_purchase(&transaction, id).await? {
            return Ok(());
        }
        let expired = purchase::Entity::find_by_id(id)
            .filter(purchase::Column::DeletedAt.lte(cutoff))
            .one(&transaction)
            .await?;
        if expired.is_none() {
            return Ok(());
        }
        let lines = lines_of_purchase(&transaction, id).await?;
        // A return in Trash still remembers its match to this purchase, to
        // say on restoring that it is gone. Nothing else needs the memory.
        let remembered = match_before_trash::Entity::find()
            .filter(match_before_trash::Column::PurchaseLineId.is_in(lines.clone()))
            .all(&transaction)
            .await?;
        for was in remembered {
            if return_of_line_is_in_trash(&transaction, was.return_line_id).await? {
                let mut was: match_before_trash::ActiveModel = was.into();
                was.purchase_line_id = Set(None);
                was.update(&transaction).await?;
            } else {
                was.delete(&transaction).await?;
            }
        }
        // Deleting the purchase took its confirmed matches away. Should one
        // be left, its return line is Unmatched.
        let matched = return_line::Entity::find()
            .filter(return_line::Column::PurchaseLineId.is_in(lines.clone()))
            .all(&transaction)
            .await?;
        for line in matched {
            unmatch(&transaction, line).await?;
        }
        price_adjustments::remove_with_lines(&transaction, lines.clone()).await?;
        let documents = document::Entity::find()
            .filter(document::Column::PurchaseId.eq(id))
            .all(&transaction)
            .await?;
        document::Entity::delete_many()
            .filter(document::Column::PurchaseId.eq(id))
            .exec(&transaction)
            .await?;
        purchase_line::Entity::delete_many()
            .filter(purchase_line::Column::PurchaseId.eq(id))
            .exec(&transaction)
            .await?;
        purchase::Entity::delete_by_id(id)
            .exec(&transaction)
            .await?;
        transaction.commit().await?;
        self.remove_document_files(documents).await;
        Ok(())
    }

    async fn remove_return_permanently(&self, id: i32, cutoff: DateTime<Utc>) -> Result<(), Error> {
        let transaction = self.db.begin().await?;
        if !lock_return(&transaction, id).await? {
            return Ok(());
        }
        let expired = return_table::Entity::find_by_id(id)
            .filter(return_table::Column::DeletedAt.lte(cutoff))
            .one(&transaction)
            .await?;
        if expired.is_none() {
            return Ok(());
        }
        let lines: Vec<i32> = return_line::Entity::find()
            .filter(return_line::Column::ReturnId.eq(id))
            .all(&transaction)
            .await?
            .into_iter()
            .map(|line| line.id)
            .collect();
        match_before_trash::Entity::delete_many()
            .filter(match_before_trash::Column::ReturnLineId.is_in(lines))
            .exec(&transaction)
            .await?;
        let documents = document::Entity::find()
            .filter(document::Column::ReturnId.eq(id))
            .all(&transaction)
            .await?;
        document::Entity::delete_many()
            .filter(document::Column::ReturnId.eq(id))
            .exec(&transaction)
            .await?;
        return_line::Entity::delete_many()
            .filter(return_line::Column::ReturnId.eq(id))
            .exec(&transaction)
            .await?;
        return_table::Entity::delete_by_id(id)
            .exec(&transaction)
            .await?;
        transaction.commit().await?;
        self.remove_document_files(documents).await;
        Ok(())
    }

    /// Removes the files of documents whose records are gone.
    async fn remove_document_files(&self, documents: Vec<document::Model>) {
        for document in documents {
            match fs::remove_file(self.documents.join(&document.stored_as)).await {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    tracing::error!(
                        "could not remove the file {} of a document that was permanently removed: {error}",
                        document.stored_as
                    );
                }
                _ => {}
            }
        }
    }
}

async fn lines_of_purchase(db: &impl ConnectionTrait, id: i32) -> Result<Vec<i32>, Error> {
    Ok(purchase_line::Entity::find()
        .filter(purchase_line::Column::PurchaseId.eq(id))
        .all(db)
        .await?
        .into_iter()
        .map(|line| line.id)
        .collect())
}

async fn deleted_purchases(
    db: &impl ConnectionTrait,
    purchases: Vec<purchase::Model>,
) -> Result<Vec<DeletedPurchase>, Error> {
    let deleted_at: HashMap<i32, DateTime<Utc>> = purchases
        .iter()
        .filter_map(|purchase| Some((purchase.id, purchase.deleted_at?)))
        .collect();
    Ok(purchases::summaries(db, purchases)
        .await?
        .into_iter()
        .filter_map(|purchase| {
            let deleted_at = *deleted_at.get(&purchase.id)?;
            Some(DeletedPurchase {
                purchase,
                deleted_at,
                permanently_removed_at: deleted_at + TIME_IN_TRASH,
            })
        })
        .collect())
}

async fn deleted_returns(
    db: &impl ConnectionTrait,
    returns: Vec<return_table::Model>,
) -> Result<Vec<DeletedReturn>, Error> {
    let deleted_at: HashMap<i32, DateTime<Utc>> = returns
        .iter()
        .filter_map(|a_return| Some((a_return.id, a_return.deleted_at?)))
        .collect();
    Ok(returns::summaries(db, returns)
        .await?
        .into_iter()
        .filter_map(|a_return| {
            let deleted_at = *deleted_at.get(&a_return.id)?;
            Some(DeletedReturn {
                a_return,
                deleted_at,
                permanently_removed_at: deleted_at + TIME_IN_TRASH,
            })
        })
        .collect())
}

/// Makes this transaction the only one that deletes or restores a return,
/// until it ends. It must be the transaction's first statement. False if
/// there is no such return.
async fn lock_return(db: &impl ConnectionTrait, id: i32) -> Result<bool, Error> {
    let locked = return_table::Entity::update_many()
        .col_expr(
            return_table::Column::RefundTotalCents,
            Expr::col(return_table::Column::RefundTotalCents),
        )
        .filter(return_table::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(locked.rows_affected > 0)
}

/// [`lock_purchase`] for the purchases that these purchase lines are on.
async fn lock_purchases_of_lines(
    db: &impl ConnectionTrait,
    line_ids: impl IntoIterator<Item = i32>,
) -> Result<(), Error> {
    let purchases_of_lines = Query::select()
        .column(purchase_line::Column::PurchaseId)
        .from(purchase_line::Entity)
        .and_where(purchase_line::Column::Id.is_in(line_ids))
        .to_owned();
    purchase::Entity::update_many()
        .col_expr(
            purchase::Column::TotalCents,
            Expr::col(purchase::Column::TotalCents),
        )
        .filter(purchase::Column::Id.in_subquery(purchases_of_lines))
        .exec(db)
        .await?;
    Ok(())
}

/// Takes the confirmed match off a return line, so that it is Unmatched.
async fn unmatch(db: &impl ConnectionTrait, line: return_line::Model) -> Result<(), Error> {
    let mut line: return_line::ActiveModel = line.into();
    line.purchase_line_id = Set(None);
    line.matched_by_person_id = Set(None);
    line.matched_at = Set(None);
    line.update(db).await?;
    Ok(())
}

/// Takes the confirmed match off a return line and remembers it, for when
/// what is moving to Trash is restored.
async fn remember_match(db: &impl ConnectionTrait, line: return_line::Model) -> Result<(), Error> {
    match_before_trash::Entity::delete_many()
        .filter(match_before_trash::Column::ReturnLineId.eq(line.id))
        .exec(db)
        .await?;
    match_before_trash::ActiveModel {
        return_line_id: Set(line.id),
        purchase_line_id: Set(line.purchase_line_id),
        matched_by_person_id: Set(line.matched_by_person_id),
        matched_at: Set(line.matched_at),
        ..Default::default()
    }
    .insert(db)
    .await?;
    unmatch(db, line).await
}

async fn return_of_line_is_in_trash(
    db: &impl ConnectionTrait,
    line_id: i32,
) -> Result<bool, Error> {
    let Some(line) = return_line::Entity::find_by_id(line_id).one(db).await? else {
        return Ok(false);
    };
    let a_return = return_table::Entity::find_by_id(line.return_id)
        .one(db)
        .await?;
    Ok(a_return.is_some_and(|a_return| a_return.deleted_at.is_some()))
}

/// Confirms again the remembered matches that are still valid, and returns
/// those that are not. A match whose return is still in Trash waits for it.
async fn bring_back_matches(
    db: &impl ConnectionTrait,
    remembered: Vec<match_before_trash::Model>,
) -> Result<Vec<MatchNotRestored>, Error> {
    let mut not_restored = Vec::new();
    for was in remembered {
        let Some(line) = return_line::Entity::find_by_id(was.return_line_id)
            .one(db)
            .await?
        else {
            continue;
        };
        if return_of_line_is_in_trash(db, line.id).await? {
            continue;
        }
        if line.purchase_line_id.is_some() {
            // A person has matched the line to something else since.
            was.delete(db).await?;
            continue;
        }
        let reason = match still_valid(db, &line, was.purchase_line_id).await? {
            Remembered::Valid(purchase_line) => {
                let mut line: return_line::ActiveModel = line.into();
                line.purchase_line_id = Set(Some(purchase_line.id));
                line.matched_by_person_id = Set(was.matched_by_person_id);
                line.matched_at = Set(was.matched_at);
                line.update(db).await?;
                was.delete(db).await?;
                continue;
            }
            Remembered::Waiting => {
                "Its purchase is in Trash. Restoring that purchase brings the match back."
                    .to_owned()
            }
            Remembered::NoLongerValid(reason) => {
                was.delete(db).await?;
                reason
            }
        };
        let product = product::Entity::find_by_id(line.product_id)
            .one(db)
            .await?
            .ok_or(Error::NotFound("product"))?;
        let product = products::described(db, vec![product])
            .await?
            .remove(&line.product_id)
            .ok_or(Error::NotFound("product"))?;
        not_restored.push(MatchNotRestored {
            return_id: line.return_id,
            return_line_id: line.id,
            product,
            quantity: line.quantity,
            reason,
        });
    }
    Ok(not_restored)
}

/// Whether a return line can still be matched to the purchase line it was
/// matched to before Trash, by the rules for confirming a match.
async fn still_valid(
    db: &impl ConnectionTrait,
    line: &return_line::Model,
    purchase_line_id: Option<i32>,
) -> Result<Remembered, Error> {
    let gone = || {
        Remembered::NoLongerValid(
            "The purchase line it was matched to no longer exists.".to_owned(),
        )
    };
    let Some(purchase_line_id) = purchase_line_id else {
        return Ok(gone());
    };
    let Some(purchase_line) = purchase_line::Entity::find_by_id(purchase_line_id)
        .one(db)
        .await?
    else {
        return Ok(gone());
    };
    let Some(purchase) = purchase::Entity::find_by_id(purchase_line.purchase_id)
        .one(db)
        .await?
    else {
        return Ok(gone());
    };
    if purchase.deleted_at.is_some() {
        return Ok(Remembered::Waiting);
    }
    if purchase.needs_review {
        return Ok(Remembered::NoLongerValid(
            "Its purchase Needs Review, so nothing on it counts yet.".to_owned(),
        ));
    }
    let product = product::Entity::find_by_id(purchase_line.product_id)
        .one(db)
        .await?;
    if let Some(product) = product
        && product.is_service
    {
        return Ok(Remembered::NoLongerValid(format!(
            "{} is now a service, and a service cannot be returned.",
            product.name
        )));
    }
    let received = i64::from(received_quantity(&purchase, &purchase_line));
    let returned_by_others: i64 = return_line::Entity::find()
        .filter(return_line::Column::PurchaseLineId.eq(purchase_line.id))
        .filter(return_line::Column::Id.ne(line.id))
        .all(db)
        .await?
        .iter()
        .map(|other| i64::from(other.quantity))
        .sum();
    let left = received - returned_by_others;
    if i64::from(line.quantity) > left {
        return Ok(Remembered::NoLongerValid(format!(
            "The return line is for {}, but only {left} can still be returned on the purchase line it was matched to.",
            line.quantity
        )));
    }
    Ok(Remembered::Valid(purchase_line))
}
