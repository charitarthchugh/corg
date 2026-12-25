use std::collections::HashMap;

use chrono::NaiveDate;
use sea_orm::{ActiveValue::Set, ConnectionTrait, QueryOrder, TransactionTrait, prelude::*};
use serde::{Deserialize, Serialize};

use super::{
    Corg, Error,
    kept::{KeptProduct, KeptPurchaseLine, received_quantity},
    locks::{lock_purchases_of_lines, lock_return},
    products::{self, Product},
    purchases::{
        PurchaseOfLine, invalid, product_numbered, quantity_when_left_out, require_membership,
        warehouse_of,
    },
};
use crate::db::{
    match_before_trash, membership, person, product,
    purchase::{self, Kind},
    purchase_line, return_line, returns,
};

/// What a person enters about a return, to record or correct it.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct ReturnDetails {
    /// The date on the return receipt, as `2026-01-15`.
    pub returned_on: String,
    /// The membership the return was made on.
    pub membership_id: i32,
    /// The return lines, at least one.
    pub lines: Vec<ReturnLineDetails>,
    /// What Costco gave back for the whole return in cents, tax included.
    pub refund_total_cents: i64,
}

/// What a person enters about one return line.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct ReturnLineDetails {
    /// The return line to correct. Without it, the line is new. A line of
    /// the return that is left out of a correction is taken off it.
    #[serde(default)]
    pub id: Option<i32>,
    /// The item number that Costco sells the product under.
    pub item_number: String,
    /// Names the product the first time its item number is recorded.
    #[serde(default)]
    pub name: String,
    /// How many went back. Left out, it is 1.
    #[serde(default = "quantity_when_left_out")]
    pub quantity: i32,
    /// What Costco gave back for the whole quantity, in cents.
    pub refund_cents: i64,
}

#[derive(Serialize)]
pub struct Return {
    pub id: i32,
    pub returned_on: String,
    pub membership: membership::Model,
    pub lines: Vec<ReturnLine>,
    pub refund_total_cents: i64,
    /// Empty once the person who added the return has lost access.
    pub added_by: Option<String>,
    /// The number under the barcode of the receipt the return was imported
    /// from. A return entered by hand has none.
    pub receipt_number: Option<String>,
    /// The document the return was read from, if it was imported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_from_document_id: Option<i32>,
    /// Whether a person must check the return before it counts.
    pub needs_review: bool,
    /// Why the return Needs Review, as found when it was imported.
    pub review_note: Option<String>,
}

#[derive(Serialize)]
pub struct ReturnLine {
    pub id: i32,
    pub product: Product,
    pub quantity: i32,
    pub refund_cents: i64,
    /// The purchase line a person confirmed the goods came from. Empty
    /// while the return line is Unmatched.
    pub purchase_line: Option<MatchedPurchaseLine>,
    /// The purchase line Corg proposes while the return line is Unmatched.
    /// It changes nothing until a person confirms it.
    pub suggested_match: Option<KeptPurchaseLine>,
}

/// The purchase line of a confirmed match.
#[derive(Serialize)]
pub struct MatchedPurchaseLine {
    pub id: i32,
    pub purchase: PurchaseOfLine,
    /// What was bought on the line.
    pub quantity: i32,
    /// Empty once the person who confirmed the match has lost access.
    pub confirmed_by: Option<String>,
}

/// A return as it appears in the list of returns.
#[derive(Clone, Serialize)]
pub struct ReturnSummary {
    pub id: i32,
    pub returned_on: String,
    pub membership: membership::Model,
    pub refund_total_cents: i64,
    pub needs_review: bool,
    pub review_note: Option<String>,
}

/// A return line that no person has matched to a purchase line yet.
#[derive(Serialize)]
pub struct UnmatchedReturnLine {
    pub id: i32,
    #[serde(rename = "return")]
    pub of_return: ReturnSummary,
    pub product: Product,
    pub quantity: i32,
    pub refund_cents: i64,
    /// The purchase line Corg proposes, if any. See [`suggested_match`].
    pub suggested_match: Option<KeptPurchaseLine>,
    /// Where the line comes on its return.
    #[serde(skip)]
    position: i32,
}

/// The purchase line a person chooses for a return line.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct ChosenPurchaseLine {
    /// The purchase line that the goods on the return line came from.
    pub purchase_line_id: i32,
}

impl ReturnDetails {
    /// Tidies what was entered and refuses what cannot be a return.
    fn checked(mut self) -> Result<(NaiveDate, Self), Error> {
        let returned_on = NaiveDate::parse_from_str(self.returned_on.trim(), "%Y-%m-%d")
            .or_else(|_| invalid("Enter the date of the return, for example 2026-01-15."))?;
        if self.lines.is_empty() {
            return invalid("Enter at least one return line.");
        }
        for line in &mut self.lines {
            line.item_number = line.item_number.trim().to_owned();
            line.name = line.name.trim().to_owned();
            if line.item_number.is_empty() {
                return invalid("Enter an item number for every return line.");
            }
            if line.quantity < 1 {
                return invalid(format!(
                    "Enter a quantity of at least 1 for item number {}.",
                    line.item_number
                ));
            }
            if line.refund_cents < 0 {
                return invalid(format!(
                    "The refund for item number {} cannot be less than zero.",
                    line.item_number
                ));
            }
        }
        if self.refund_total_cents < 0 {
            return invalid("The refund total cannot be less than zero.");
        }
        Ok((returned_on, self))
    }
}

impl Corg {
    /// Records a return that `added_by` entered by hand. Its lines start
    /// Unmatched, so it changes nothing about what is Kept.
    pub async fn record_return(
        &self,
        added_by: &person::Model,
        details: ReturnDetails,
    ) -> Result<Return, Error> {
        let (returned_on, details) = details.checked()?;
        let transaction = self.db.begin().await?;
        require_membership(&transaction, details.membership_id).await?;
        let recorded = returns::ActiveModel {
            returned_on: Set(returned_on),
            membership_id: Set(details.membership_id),
            refund_total_cents: Set(details.refund_total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            ..Default::default()
        }
        .insert(&transaction)
        .await?;
        for (position, line) in details.lines.iter().enumerate() {
            if line.id.is_some() {
                return invalid("A new return cannot contain an existing return line.");
            }
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            new_line(recorded.id, product.id, position, line)
                .insert(&transaction)
                .await?;
        }
        let recorded = load_return(&transaction, recorded.id).await?;
        transaction.commit().await?;
        self.with_suggested_matches(recorded).await
    }

    /// Replaces what is recorded about a return, also one that Needs Review.
    /// Lines given with their id stay the same return lines, lines without
    /// one are added, and lines left out are removed with their matches.
    ///
    /// A line that stays keeps its confirmed match, so the correction is
    /// refused if the match rules would refuse that match now.
    pub async fn correct_return(&self, id: i32, details: ReturnDetails) -> Result<Return, Error> {
        let (returned_on, details) = details.checked()?;
        let transaction = self.db.begin().await?;
        if !lock_return(&transaction, id).await? {
            return Err(Error::NotFound("return"));
        }
        let a_return = returns::Entity::find_by_id(id)
            .filter(returns::Column::DeletedAt.is_null())
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("return"))?;
        let mut removed: HashMap<i32, return_line::Model> = return_line::Entity::find()
            .filter(return_line::Column::ReturnId.eq(id))
            .all(&transaction)
            .await?
            .into_iter()
            .map(|line| (line.id, line))
            .collect();
        // Nobody else matches to the purchases these lines are matched to
        // until it is decided whether their matches still hold.
        let matched_to = removed.values().filter_map(|line| line.purchase_line_id);
        lock_purchases_of_lines(&transaction, matched_to).await?;
        require_membership(&transaction, details.membership_id).await?;
        let mut a_return: returns::ActiveModel = a_return.into();
        a_return.returned_on = Set(returned_on);
        a_return.membership_id = Set(details.membership_id);
        a_return.refund_total_cents = Set(details.refund_total_cents);
        a_return.update(&transaction).await?;

        let mut still_matched = Vec::new();
        for (position, line) in details.lines.iter().enumerate() {
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            let mut corrected = new_line(id, product.id, position, line);
            let Some(line_id) = line.id else {
                corrected.insert(&transaction).await?;
                continue;
            };
            let Some(recorded) = removed.remove(&line_id) else {
                return invalid("A return line does not belong to this return.");
            };
            corrected.id = Set(line_id);
            let corrected = corrected.update(&transaction).await?;
            if let Some(purchase_line_id) = recorded.purchase_line_id {
                still_matched.push((corrected, purchase_line_id, &line.item_number));
            }
        }
        // Every line has its corrected quantity by now, so lines matched to
        // the same purchase line are counted as they will be.
        for (line, purchase_line_id, item_number) in still_matched {
            if let CanMatch::No(why_not) = can_match(&transaction, &line, purchase_line_id).await? {
                return invalid(format!(
                    "The return line for item number {item_number} has a confirmed match that this correction makes invalid. {} Undo the match first.",
                    why_not.when_confirming()
                ));
            }
        }
        if !removed.is_empty() {
            match_before_trash::Entity::delete_many()
                .filter(match_before_trash::Column::ReturnLineId.is_in(removed.keys().copied()))
                .exec(&transaction)
                .await?;
            return_line::Entity::delete_many()
                .filter(return_line::Column::Id.is_in(removed.into_keys()))
                .exec(&transaction)
                .await?;
        }
        let corrected = load_return(&transaction, id).await?;
        transaction.commit().await?;
        self.with_suggested_matches(corrected).await
    }

    /// Every return in the household, newest first.
    pub async fn returns(&self) -> Result<Vec<ReturnSummary>, Error> {
        self.return_summaries(false).await
    }

    /// The returns, newest first: all of them, or only those that Need
    /// Review. One that is in Trash is left out.
    pub(super) async fn return_summaries(
        &self,
        only_needing_review: bool,
    ) -> Result<Vec<ReturnSummary>, Error> {
        let mut returns = returns::Entity::find().filter(returns::Column::DeletedAt.is_null());
        if only_needing_review {
            returns = returns.filter(returns::Column::NeedsReview.eq(true));
        }
        let returns = returns.all(&self.db).await?;
        let mut returns = summaries(&self.db, returns).await?;
        returns
            .sort_by(|one, other| (&other.returned_on, other.id).cmp(&(&one.returned_on, one.id)));
        Ok(returns)
    }

    /// A return with its lines and the purchase line of each confirmed match.
    pub async fn a_return(&self, id: i32) -> Result<Return, Error> {
        let a_return = load_return(&self.db, id).await?;
        self.with_suggested_matches(a_return).await
    }

    /// Fills in the Suggested Match of each Unmatched line of a return. It
    /// is worked out each time and stored nowhere, so it cannot count.
    pub(super) async fn with_suggested_matches(
        &self,
        mut a_return: Return,
    ) -> Result<Return, Error> {
        if a_return
            .lines
            .iter()
            .all(|line| line.purchase_line.is_some())
        {
            return Ok(a_return);
        }
        let kept = self.kept().await?;
        for line in &mut a_return.lines {
            if line.purchase_line.is_none() {
                line.suggested_match =
                    suggested_match(&kept, line.product.id, line.quantity, &a_return.returned_on);
            }
        }
        Ok(a_return)
    }

    /// Confirms that the goods on a return line came from a purchase line,
    /// which lowers what is Kept on it. A return line that already has a
    /// purchase line moves to the one chosen now.
    ///
    /// The goods must have been received and not already returned. A
    /// service cannot be returned, and nor can what was Cancelled.
    pub async fn confirm_match(
        &self,
        confirmed_by: &person::Model,
        return_id: i32,
        line_id: i32,
        chosen: ChosenPurchaseLine,
    ) -> Result<Return, Error> {
        let transaction = self.db.begin().await?;
        // Whoever else is matching to this purchase, or correcting it, waits
        // here until this match is decided. That keeps two people from
        // returning the same goods at once.
        if lock_purchases_of_lines(&transaction, [chosen.purchase_line_id]).await? == 0 {
            return Err(Error::NotFound("purchase line"));
        }
        let line = return_line::Entity::find_by_id(line_id)
            .filter(return_line::Column::ReturnId.eq(return_id))
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("return line"))?;
        let needs_review = returns::Entity::find_by_id(return_id)
            .one(&transaction)
            .await?
            .is_some_and(|a_return| a_return.needs_review);
        if needs_review {
            return invalid(
                "This return Needs Review, so its return lines do not count yet. Approve it before you match them.",
            );
        }
        let purchase_line = match can_match(&transaction, &line, chosen.purchase_line_id).await? {
            CanMatch::Yes(purchase_line) => purchase_line,
            // Nothing in Trash can be returned.
            CanMatch::No(WhyNot::Gone | WhyNot::InTrash) => {
                return Err(Error::NotFound("purchase line"));
            }
            CanMatch::No(why_not) => return invalid(why_not.when_confirming()),
        };
        let mut line: return_line::ActiveModel = line.into();
        line.purchase_line_id = Set(Some(purchase_line.id));
        line.matched_by_person_id = Set(Some(confirmed_by.id));
        line.matched_at = Set(Some(self.clock.now()));
        line.update(&transaction).await?;
        // A person has now decided where the goods came from, so a match
        // remembered from before Trash is not brought back.
        match_before_trash::Entity::delete_many()
            .filter(match_before_trash::Column::ReturnLineId.eq(line_id))
            .exec(&transaction)
            .await?;
        let matched = load_return(&transaction, return_id).await?;
        transaction.commit().await?;
        self.with_suggested_matches(matched).await
    }

    /// Undoes a confirmed match. The return line is Unmatched again, and
    /// what is Kept on its purchase line goes back up.
    pub async fn undo_match(&self, return_id: i32, line_id: i32) -> Result<Return, Error> {
        let transaction = self.db.begin().await?;
        let line = return_line::Entity::find_by_id(line_id)
            .filter(return_line::Column::ReturnId.eq(return_id))
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("return line"))?;
        unmatch(&transaction, line).await?;
        let unmatched = load_return(&transaction, return_id).await?;
        transaction.commit().await?;
        self.with_suggested_matches(unmatched).await
    }

    /// The purchase lines each Unmatched line of a return could be matched
    /// to, by return line: those of its product with at least its quantity
    /// Kept, newest purchase first.
    pub async fn purchase_lines_to_choose_from(
        &self,
        a_return: &Return,
    ) -> Result<HashMap<i32, Vec<KeptPurchaseLine>>, Error> {
        let kept = self.kept().await?;
        let unmatched = a_return
            .lines
            .iter()
            .filter(|line| line.purchase_line.is_none());
        Ok(unmatched
            .map(|line| {
                let of_product = kept.iter().find(|kept| kept.product.id == line.product.id);
                let purchase_lines = of_product.map_or(&[][..], |kept| &kept.purchase_lines);
                let enough_kept = purchase_lines
                    .iter()
                    .filter(|purchase_line| purchase_line.kept_quantity >= line.quantity);
                (line.id, enough_kept.cloned().collect())
            })
            .collect())
    }

    /// Every return line still waiting for a person to confirm where its
    /// goods came from, newest return first.
    pub async fn unmatched_return_lines(&self) -> Result<Vec<UnmatchedReturnLine>, Error> {
        let lines = return_line::Entity::find()
            .filter(return_line::Column::PurchaseLineId.is_null())
            .all(&self.db)
            .await?;
        let returns = returns::Entity::find()
            .filter(returns::Column::Id.is_in(lines.iter().map(|line| line.return_id)))
            // The lines of a return in Trash wait for nobody.
            .filter(returns::Column::DeletedAt.is_null())
            .all(&self.db)
            .await?;
        let returns: HashMap<i32, ReturnSummary> = summaries(&self.db, returns)
            .await?
            .into_iter()
            .map(|summary| (summary.id, summary))
            .collect();
        let products = product::Entity::find()
            .filter(product::Column::Id.is_in(lines.iter().map(|line| line.product_id)))
            .all(&self.db)
            .await?;
        let products = products::described(&self.db, products).await?;
        let kept = if lines.is_empty() {
            Vec::new()
        } else {
            self.kept().await?
        };
        let mut unmatched: Vec<UnmatchedReturnLine> = lines
            .into_iter()
            .filter_map(|line| {
                let of_return = returns.get(&line.return_id)?.clone();
                Some(UnmatchedReturnLine {
                    id: line.id,
                    suggested_match: suggested_match(
                        &kept,
                        line.product_id,
                        line.quantity,
                        &of_return.returned_on,
                    ),
                    of_return,
                    product: products.get(&line.product_id)?.clone(),
                    quantity: line.quantity,
                    refund_cents: line.refund_cents,
                    position: line.position,
                })
            })
            .collect();
        unmatched.sort_by(|one, other| {
            (&other.of_return.returned_on, other.of_return.id)
                .cmp(&(&one.of_return.returned_on, one.of_return.id))
                .then((one.position, one.id).cmp(&(other.position, other.id)))
        });
        Ok(unmatched)
    }
}

/// The Suggested Match for an Unmatched return line of a product, with
/// this quantity, on a return of this date (as `2026-01-15`).
///
/// A purchase line is a candidate when it is for the same product, its
/// purchase was made on or before the day of the return, and at least the
/// return line's quantity is still Kept on it. That leaves out services,
/// purchases that Need Review, what is not Delivered yet, and what has
/// already gone back on confirmed return lines.
///
/// Of several candidates, the one from the newest purchase is suggested. If
/// two purchases have the same date, the one recorded later wins, and on
/// one purchase the line that comes first. `kept` lists purchase lines in
/// exactly that order, so the answer is the same each time.
fn suggested_match(
    kept: &[KeptProduct],
    product_id: i32,
    quantity: i32,
    returned_on: &str,
) -> Option<KeptPurchaseLine> {
    let of_product = kept.iter().find(|kept| kept.product.id == product_id)?;
    let mut candidates = of_product.purchase_lines.iter().filter(|purchase_line| {
        purchase_line.kept_quantity >= quantity
            && purchase_line.purchase.purchased_on.as_str() <= returned_on
    });
    candidates.next().cloned()
}

/// Returns as the lists show them, in the order given.
pub(super) async fn summaries(
    db: &impl ConnectionTrait,
    returns: Vec<returns::Model>,
) -> Result<Vec<ReturnSummary>, Error> {
    let memberships: HashMap<i32, membership::Model> = membership::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .map(|membership| (membership.id, membership))
        .collect();
    Ok(returns
        .into_iter()
        .filter_map(|a_return| {
            Some(ReturnSummary {
                id: a_return.id,
                returned_on: a_return.returned_on.to_string(),
                membership: memberships.get(&a_return.membership_id)?.clone(),
                refund_total_cents: a_return.refund_total_cents,
                needs_review: a_return.needs_review,
                review_note: a_return.review_note,
            })
        })
        .collect())
}

/// A return with its lines. One that is in Trash is not found, so nothing
/// that ends by loading the return can change it there.
pub(super) async fn load_return(db: &impl ConnectionTrait, id: i32) -> Result<Return, Error> {
    let a_return = returns::Entity::find_by_id(id)
        .filter(returns::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(Error::NotFound("return"))?;
    described(db, a_return).await
}

/// A return with its lines, wherever it is: Trash describes what it holds
/// with this.
pub(super) async fn described(
    db: &impl ConnectionTrait,
    a_return: returns::Model,
) -> Result<Return, Error> {
    let id = a_return.id;
    let membership = membership::Entity::find_by_id(a_return.membership_id)
        .one(db)
        .await?
        .ok_or(Error::NotFound("membership"))?;
    let lines = return_line::Entity::find()
        .filter(return_line::Column::ReturnId.eq(id))
        .order_by_asc(return_line::Column::Position)
        .order_by_asc(return_line::Column::Id)
        .all(db)
        .await?;
    let products = product::Entity::find()
        .filter(product::Column::Id.is_in(lines.iter().map(|line| line.product_id)))
        .all(db)
        .await?;
    let products = products::described(db, products).await?;
    let purchase_lines: HashMap<i32, purchase_line::Model> = purchase_line::Entity::find()
        .filter(
            purchase_line::Column::Id.is_in(lines.iter().filter_map(|line| line.purchase_line_id)),
        )
        .all(db)
        .await?
        .into_iter()
        .map(|line| (line.id, line))
        .collect();
    let purchases: HashMap<i32, purchase::Model> = purchase::Entity::find()
        .filter(purchase::Column::Id.is_in(purchase_lines.values().map(|line| line.purchase_id)))
        .all(db)
        .await?
        .into_iter()
        .map(|purchase| (purchase.id, purchase))
        .collect();
    let people = [a_return.added_by_person_id]
        .into_iter()
        .chain(lines.iter().map(|line| line.matched_by_person_id))
        .flatten();
    let people: HashMap<i32, String> = person::Entity::find()
        .filter(person::Column::Id.is_in(people))
        .all(db)
        .await?
        .into_iter()
        .map(|person| (person.id, person.name))
        .collect();
    let name_of = |person: Option<i32>| person.and_then(|id| people.get(&id).cloned());
    let matched = |line: &return_line::Model| {
        let purchase_line = purchase_lines.get(&line.purchase_line_id?)?;
        let purchase = purchases.get(&purchase_line.purchase_id)?;
        Some(MatchedPurchaseLine {
            id: purchase_line.id,
            purchase: PurchaseOfLine {
                id: purchase.id,
                purchased_on: purchase.purchased_on.to_string(),
                warehouse: warehouse_of(purchase),
                order_number: purchase.order_number.clone(),
            },
            quantity: purchase_line.quantity,
            confirmed_by: name_of(line.matched_by_person_id),
        })
    };
    let lines = lines
        .iter()
        .filter_map(|line| {
            Some(ReturnLine {
                id: line.id,
                product: products.get(&line.product_id)?.clone(),
                quantity: line.quantity,
                refund_cents: line.refund_cents,
                purchase_line: matched(line),
                // Whoever shows the return fills it in: see
                // `Corg::with_suggested_matches`.
                suggested_match: None,
            })
        })
        .collect();
    Ok(Return {
        id: a_return.id,
        returned_on: a_return.returned_on.to_string(),
        membership,
        lines,
        refund_total_cents: a_return.refund_total_cents,
        added_by: name_of(a_return.added_by_person_id),
        receipt_number: a_return.receipt_number,
        read_from_document_id: a_return.read_from_document_id,
        needs_review: a_return.needs_review,
        review_note: a_return.review_note,
    })
}

/// A return line as a person entered it, before it is saved.
fn new_line(
    return_id: i32,
    product_id: i32,
    position: usize,
    line: &ReturnLineDetails,
) -> return_line::ActiveModel {
    return_line::ActiveModel {
        return_id: Set(return_id),
        product_id: Set(product_id),
        position: Set(position as i32),
        quantity: Set(line.quantity),
        refund_cents: Set(line.refund_cents),
        ..Default::default()
    }
}

/// Whether a return line can be matched to a purchase line.
pub(super) enum CanMatch {
    Yes(purchase_line::Model),
    No(WhyNot),
}

/// Why a return line cannot be matched to a purchase line.
pub(super) enum WhyNot {
    /// There is no such purchase line.
    Gone,
    /// Its purchase is in Trash, where nothing counts.
    InTrash,
    /// Its purchase Needs Review, so nothing on it counts yet.
    NeedsReview,
    /// It is for another product than the return line.
    AnotherProduct {
        of_purchase_line: product::Model,
        of_return_line: Option<product::Model>,
    },
    /// Its product is a service.
    Service(product::Model),
    /// Less was received on it, and not already returned, than the return
    /// line is for.
    TooMany {
        wanted: i32,
        received: i64,
        returned_by_others: i64,
        online: bool,
        /// All of the line was Cancelled.
        cancelled: bool,
    },
}

/// The rules for a match, wherever one is confirmed, brought back from
/// Trash or kept through a correction. A return line is matched to a
/// purchase line of the same product, on a purchase that counts, for no
/// more than was received there and not already returned. A service cannot
/// be returned.
///
/// The purchase must be locked first: see [`super::locks`].
pub(super) async fn can_match(
    db: &impl ConnectionTrait,
    line: &return_line::Model,
    purchase_line_id: i32,
) -> Result<CanMatch, Error> {
    let Some(purchase_line) = purchase_line::Entity::find_by_id(purchase_line_id)
        .one(db)
        .await?
    else {
        return Ok(CanMatch::No(WhyNot::Gone));
    };
    let Some(purchase) = purchase::Entity::find_by_id(purchase_line.purchase_id)
        .one(db)
        .await?
    else {
        return Ok(CanMatch::No(WhyNot::Gone));
    };
    if purchase.deleted_at.is_some() {
        return Ok(CanMatch::No(WhyNot::InTrash));
    }
    if purchase.needs_review {
        return Ok(CanMatch::No(WhyNot::NeedsReview));
    }
    let product = product::Entity::find_by_id(purchase_line.product_id)
        .one(db)
        .await?
        .ok_or(Error::NotFound("product"))?;
    if product.id != line.product_id {
        return Ok(CanMatch::No(WhyNot::AnotherProduct {
            of_purchase_line: product,
            of_return_line: product::Entity::find_by_id(line.product_id).one(db).await?,
        }));
    }
    if product.is_service {
        return Ok(CanMatch::No(WhyNot::Service(product)));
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
    if i64::from(line.quantity) > received - returned_by_others {
        return Ok(CanMatch::No(WhyNot::TooMany {
            wanted: line.quantity,
            received,
            returned_by_others,
            online: purchase.kind == Kind::Online,
            cancelled: purchase_line.cancelled_quantity == purchase_line.quantity,
        }));
    }
    Ok(CanMatch::Yes(purchase_line))
}

impl WhyNot {
    /// The refusal as a person reads it who is confirming the match, or
    /// correcting a return whose match is confirmed.
    pub(super) fn when_confirming(&self) -> String {
        match self {
            Self::Gone | Self::InTrash => "That purchase line does not exist now.".to_owned(),
            Self::NeedsReview => "That purchase Needs Review, so nothing on it counts yet. Approve it before you match a return line to it.".to_owned(),
            Self::AnotherProduct {
                of_purchase_line,
                of_return_line,
            } => {
                let of_return_line = match of_return_line {
                    Some(product) => format!("{}, item number {}", product.name, product.item_number),
                    None => "another product".to_owned(),
                };
                format!(
                    "That purchase line is for {}, item number {}, but the return line is for {of_return_line}. You can match a return line only to a purchase line of the same product.",
                    of_purchase_line.name, of_purchase_line.item_number
                )
            }
            Self::Service(product) => format!(
                "{} is a service, and a service cannot be returned.",
                product.name
            ),
            Self::TooMany {
                online: true,
                received: 0,
                cancelled: true,
                ..
            } => "That purchase line was Cancelled, so nothing on it can be returned.".to_owned(),
            Self::TooMany {
                online: true,
                received: 0,
                ..
            } => "Nothing on that purchase line is Delivered yet, so nothing on it can be returned."
                .to_owned(),
            Self::TooMany {
                wanted,
                received,
                returned_by_others,
                online,
                ..
            } => {
                let received_as = if *online { "Delivered" } else { "bought" };
                format!(
                    "The return line is for {wanted}, but only {} can still be returned on that purchase line: {received} {received_as} and {returned_by_others} already returned.",
                    received - returned_by_others
                )
            }
        }
    }
}

/// Takes the confirmed match off a return line, so that it is Unmatched.
pub(super) async fn unmatch(
    db: &impl ConnectionTrait,
    line: return_line::Model,
) -> Result<(), Error> {
    let mut line: return_line::ActiveModel = line.into();
    line.purchase_line_id = Set(None);
    line.matched_by_person_id = Set(None);
    line.matched_at = Set(None);
    line.update(db).await?;
    Ok(())
}

/// How much of each purchase line is on confirmed return lines. A purchase
/// line with nothing returned is left out.
pub(super) async fn returned_quantities(
    db: &impl ConnectionTrait,
) -> Result<HashMap<i32, i64>, Error> {
    let matched = return_line::Entity::find()
        .filter(return_line::Column::PurchaseLineId.is_not_null())
        .all(db)
        .await?;
    let mut returned = HashMap::new();
    for line in matched {
        if let Some(purchase_line) = line.purchase_line_id {
            *returned.entry(purchase_line).or_default() += i64::from(line.quantity);
        }
    }
    Ok(returned)
}
