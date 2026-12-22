use sea_orm::{ActiveValue::Set, QueryOrder, SqlErr, TransactionTrait, prelude::*};
use serde::Serialize;

use super::{
    Corg, Error,
    documents::{EvidenceOf, MAX_DOCUMENT_BYTES},
    purchases::{
        Purchase, PurchaseLineDetails, PurchaseSummary, check_lines, invalid, load_purchase,
        new_line, product_for, product_numbered, require_membership,
    },
    returns::{Return, ReturnSummary, load_return},
};
use crate::{
    db::{
        document::MediaType,
        membership, person,
        purchase::{self, Kind},
        return_line, returns,
    },
    import::{self, Original, ReceiptOf, Unreadable, WarehouseReceipt},
    money,
};

/// What came of importing a document.
#[derive(Serialize)]
pub struct Import {
    pub outcome: Outcome,
    #[serde(flatten)]
    pub imported: Imported,
}

/// What a document was imported as: the purchase or the return that Corg
/// recognised in it.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Imported {
    Purchase(Box<Purchase>),
    Return(Box<Return>),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The purchase or return is new. It may Need Review.
    Imported,
    /// The receipt was imported before. Nothing was changed.
    AlreadyImported,
}

/// What a person must check before it counts.
#[derive(Serialize)]
pub struct NeedsReview {
    pub purchases: Vec<PurchaseSummary>,
    pub returns: Vec<ReturnSummary>,
}

/// Why a receipt does not add up to what it prints, if it does not.
fn why_review(receipt: &WarehouseReceipt) -> Option<String> {
    let (a_line, the_lines) = match receipt.receipt_of {
        ReceiptOf::Purchase => ("purchase line", "purchase lines"),
        ReceiptOf::Return => ("return line", "return lines"),
    };
    let difference = |printed: i64, found: i64| {
        let more_or_less = if printed > found { "more" } else { "less" };
        format!(
            "${} {more_or_less}",
            money::dollars((printed - found).abs())
        )
    };
    let lines: i64 = receipt
        .lines
        .iter()
        .map(|line| line.price_cents - line.discount_cents)
        .sum();
    let mut notes = Vec::new();
    if receipt.unapplied_discount_cents > 0 {
        notes.push(format!(
            "A discount of ${} names an item that is not on the receipt, so it was not taken off any {a_line}.",
            money::dollars(receipt.unapplied_discount_cents)
        ));
    }
    if let Some(subtotal) = receipt.subtotal_cents
        && subtotal != lines
    {
        notes.push(format!(
            "The {the_lines} come to ${} after their discounts, but the receipt prints a subtotal of ${}: {}.",
            money::dollars(lines),
            money::dollars(subtotal),
            difference(subtotal, lines)
        ));
    }
    let (before_tax, named) = match receipt.subtotal_cents {
        Some(subtotal) => (subtotal, "subtotal"),
        None => (lines, the_lines),
    };
    let with_tax = before_tax + receipt.tax_cents;
    if with_tax != receipt.total_cents {
        notes.push(format!(
            "The {named} and the tax come to ${}, but the receipt prints a total of ${}: {}.",
            money::dollars(with_tax),
            money::dollars(receipt.total_cents),
            difference(receipt.total_cents, with_tax)
        ));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

impl Corg {
    /// Reads a purchase or a return from an uploaded document and records
    /// it, with the upload as its document. This is the one way in for
    /// every import. Which of the two it is, is read from the document.
    ///
    /// A purchase or return whose lines do not add up to the printed total
    /// Needs Review. A receipt that was imported before changes nothing.
    pub async fn import_document(
        &self,
        added_by: &person::Model,
        membership_id: Option<i32>,
        name: &str,
        contents: Vec<u8>,
    ) -> Result<Import, Error> {
        if contents.is_empty() {
            return invalid("Choose a file to import.");
        }
        if contents.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::DocumentTooLarge);
        }
        let read = tokio::task::spawn_blocking(move || import::read(contents)).await??;
        let receipt = read.receipt;
        if receipt.receipt_of == ReceiptOf::Return {
            return self
                .import_return(added_by, membership_id, name, receipt, read.original)
                .await;
        }
        if let Some(purchase) = self.imported_before(&receipt.receipt_number).await? {
            return Ok(purchase);
        }

        let mut lines: Vec<PurchaseLineDetails> = receipt
            .lines
            .iter()
            .map(|line| PurchaseLineDetails {
                id: None,
                item_number: line.item_number.clone(),
                name: line.name.clone(),
                quantity: line.quantity,
                price_cents: line.price_cents,
                discount_cents: line.discount_cents,
            })
            .collect();
        check_lines(&mut lines).map_err(|error| Unreadable::Implausible(error.to_string()))?;
        let review_note = why_review(&receipt);
        let membership_id = self.membership_of_import(membership_id).await?;
        let (media_type, original) = as_document(read.original);

        let transaction = self.db.begin().await?;
        let purchase = purchase::ActiveModel {
            kind: Set(Kind::Warehouse),
            purchased_on: Set(receipt.purchased_on),
            warehouse: Set(receipt.warehouse),
            membership_id: Set(membership_id),
            tax_cents: Set(receipt.tax_cents),
            total_cents: Set(receipt.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            receipt_number: Set(Some(receipt.receipt_number.clone())),
            needs_review: Set(review_note.is_some()),
            review_note: Set(review_note),
            ..Default::default()
        }
        .insert(&transaction)
        .await;
        let purchase = match purchase {
            Ok(purchase) => purchase,
            Err(error) => {
                // Someone else may have imported the same receipt just now.
                let taken = matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_)));
                drop(transaction);
                return match self.imported_before(&receipt.receipt_number).await? {
                    Some(purchase) if taken => Ok(purchase),
                    _ => Err(error.into()),
                };
            }
        };
        for (position, line) in lines.iter().enumerate() {
            let product = product_for(&transaction, line).await?;
            new_line(purchase.id, product.id, position, line)
                .insert(&transaction)
                .await?;
        }
        let document = self
            .store_document(
                &transaction,
                added_by,
                EvidenceOf::Purchase(purchase.id),
                name,
                media_type,
                original,
            )
            .await?;
        let recorded = match load_purchase(&transaction, purchase.id).await {
            Ok(purchase) => transaction.commit().await.map(|()| purchase),
            Err(error) => {
                self.discard_document_file(&document).await;
                return Err(error);
            }
        };
        match recorded {
            Ok(purchase) => Ok(Import {
                outcome: Outcome::Imported,
                imported: Imported::Purchase(Box::new(purchase)),
            }),
            Err(error) => {
                self.discard_document_file(&document).await;
                Err(error.into())
            }
        }
    }

    /// Records the return that a receipt was read as. Its lines start
    /// Unmatched, so it changes nothing about what is Kept.
    async fn import_return(
        &self,
        added_by: &person::Model,
        membership_id: Option<i32>,
        name: &str,
        receipt: WarehouseReceipt,
        original: Original,
    ) -> Result<Import, Error> {
        if let Some(a_return) = self.return_imported_before(&receipt.receipt_number).await? {
            return Ok(a_return);
        }
        for line in &receipt.lines {
            if line.discount_cents > line.price_cents {
                let why = format!(
                    "the refund for item {} would be less than zero.",
                    line.item_number
                );
                return Err(Unreadable::Implausible(why).into());
            }
        }
        let review_note = why_review(&receipt);
        let membership_id = self.membership_of_import(membership_id).await?;
        let (media_type, original) = as_document(original);

        let transaction = self.db.begin().await?;
        let a_return = returns::ActiveModel {
            returned_on: Set(receipt.purchased_on),
            membership_id: Set(membership_id),
            refund_total_cents: Set(receipt.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            receipt_number: Set(Some(receipt.receipt_number.clone())),
            needs_review: Set(review_note.is_some()),
            review_note: Set(review_note),
            ..Default::default()
        }
        .insert(&transaction)
        .await;
        let a_return = match a_return {
            Ok(a_return) => a_return,
            Err(error) => {
                // Someone else may have imported the same receipt just now.
                let taken = matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_)));
                drop(transaction);
                return match self.return_imported_before(&receipt.receipt_number).await? {
                    Some(a_return) if taken => Ok(a_return),
                    _ => Err(error.into()),
                };
            }
        };
        for (position, line) in receipt.lines.iter().enumerate() {
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            return_line::ActiveModel {
                return_id: Set(a_return.id),
                product_id: Set(product.id),
                position: Set(position as i32),
                quantity: Set(line.quantity),
                refund_cents: Set(line.price_cents - line.discount_cents),
                ..Default::default()
            }
            .insert(&transaction)
            .await?;
        }
        let document = self
            .store_document(
                &transaction,
                added_by,
                EvidenceOf::Return(a_return.id),
                name,
                media_type,
                original,
            )
            .await?;
        let recorded = match load_return(&transaction, a_return.id).await {
            Ok(a_return) => transaction.commit().await.map(|()| a_return),
            Err(error) => {
                self.discard_document_file(&document).await;
                return Err(error);
            }
        };
        match recorded {
            Ok(a_return) => Ok(Import {
                outcome: Outcome::Imported,
                imported: Imported::Return(Box::new(a_return)),
            }),
            Err(error) => {
                self.discard_document_file(&document).await;
                Err(error.into())
            }
        }
    }

    /// Everything that Needs Review, newest first.
    pub async fn needs_review(&self) -> Result<NeedsReview, Error> {
        Ok(NeedsReview {
            purchases: self.purchase_summaries(true).await?,
            returns: self.return_summaries(true).await?,
        })
    }

    /// Records that a person has checked a return, so that its return
    /// lines can be matched from now on.
    pub async fn approve_return(&self, id: i32) -> Result<Return, Error> {
        let a_return = returns::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("return"))?;
        if a_return.needs_review {
            let mut a_return: returns::ActiveModel = a_return.into();
            a_return.needs_review = Set(false);
            a_return.review_note = Set(None);
            a_return.update(&self.db).await?;
        }
        load_return(&self.db, id).await
    }

    /// Records that a person has checked a purchase, so that it counts
    /// from now on.
    pub async fn approve_purchase(&self, id: i32) -> Result<Purchase, Error> {
        let purchase = purchase::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        if purchase.needs_review {
            let mut purchase: purchase::ActiveModel = purchase.into();
            purchase.needs_review = Set(false);
            purchase.review_note = Set(None);
            purchase.update(&self.db).await?;
        }
        load_purchase(&self.db, id).await
    }

    /// The purchase a receipt was imported as, if it was imported before.
    async fn imported_before(&self, receipt_number: &str) -> Result<Option<Import>, Error> {
        let purchase = purchase::Entity::find()
            .filter(purchase::Column::ReceiptNumber.eq(receipt_number))
            .one(&self.db)
            .await?;
        Ok(match purchase {
            Some(purchase) => Some(Import {
                outcome: Outcome::AlreadyImported,
                imported: Imported::Purchase(Box::new(load_purchase(&self.db, purchase.id).await?)),
            }),
            None => None,
        })
    }

    /// The return a receipt was imported as, if it was imported before.
    async fn return_imported_before(&self, receipt_number: &str) -> Result<Option<Import>, Error> {
        let a_return = returns::Entity::find()
            .filter(returns::Column::ReceiptNumber.eq(receipt_number))
            .one(&self.db)
            .await?;
        Ok(match a_return {
            Some(a_return) => Some(Import {
                outcome: Outcome::AlreadyImported,
                imported: Imported::Return(Box::new(load_return(&self.db, a_return.id).await?)),
            }),
            None => None,
        })
    }

    /// The membership an import was made on: the one chosen, or the only
    /// one the household has.
    async fn membership_of_import(&self, chosen: Option<i32>) -> Result<i32, Error> {
        if let Some(id) = chosen {
            require_membership(&self.db, id).await?;
            return Ok(id);
        }
        let memberships = membership::Entity::find()
            .order_by_asc(membership::Column::Id)
            .all(&self.db)
            .await?;
        match &memberships[..] {
            [only] => Ok(only.id),
            _ => invalid("Choose the membership the purchase was made on."),
        }
    }
}

/// The media type and the contents to keep an upload as.
fn as_document(original: Original) -> (MediaType, Vec<u8>) {
    match original {
        Original::Pdf(pdf) => (MediaType::Pdf, pdf),
        Original::SavedPage(page) => (MediaType::Html, page),
    }
}
