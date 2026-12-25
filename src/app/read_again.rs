//! Reading an imported purchase or return again from its document. The
//! new reading replaces what is recorded, with what people corrected by
//! hand (ADR 0007).

use std::io::ErrorKind;

use sea_orm::{ActiveValue::Set, ConnectionTrait, TransactionTrait, prelude::*};
use tokio::fs;

use super::{
    Corg, Error,
    imports::{
        check_refunds, order_lines, receipt_lines, record_return_lines, why_review_order,
        why_review_receipt,
    },
    locks::{lock_purchase, lock_purchases_of_lines, lock_return},
    online_orders::Progress,
    price_adjustments,
    purchases::{Purchase, PurchaseLineDetails, load_purchase, new_line, product_numbered},
    returns::{Return, load_return, unmatch},
    trash::{forget_matches_to_lines, lines_of_purchase, matches_of_returns_in_trash},
};
use crate::{
    db::{
        document, match_before_trash, price_adjustment, product,
        purchase::{self, Kind},
        purchase_line, return_line, returns,
    },
    import::{self, Document, ReceiptOf, WarehouseReceipt},
};

/// What a person is told before a purchase or return is read again: what
/// will go.
pub(super) fn warning(
    what: &str,
    confirmed_matches: usize,
    matches_of_returns_in_trash: Option<usize>,
    matches_of_purchases_in_trash: Option<usize>,
    price_adjustments: Option<usize>,
) -> String {
    let matches_of_purchases_in_trash = match matches_of_purchases_in_trash {
        Some(lost) => format!(
            " Matches of purchases in Trash that do not come back when you restore the purchase: {lost}."
        ),
        None => String::new(),
    };
    let matches_of_returns_in_trash = match matches_of_returns_in_trash {
        Some(lost) => format!(
            " Matches of returns in Trash that do not come back when you restore the return: {lost}."
        ),
        None => String::new(),
    };
    let price_adjustments = match price_adjustments {
        Some(removed) => format!(" Price Adjustments that are removed: {removed}."),
        None => String::new(),
    };
    format!(
        "If Corg reads this {what} again from its document, the new reading replaces it. Corrections that people made to it are lost. Confirmed matches that become Unmatched: {confirmed_matches}.{matches_of_returns_in_trash}{matches_of_purchases_in_trash}{price_adjustments} You cannot undo this."
    )
}

/// The document that a purchase or return can be read again from: the one
/// it remembers that it was read from. One entered by hand, or imported
/// before Corg remembered this, has none and cannot be read again.
fn document_to_read_again(read_from: Option<i32>, what: &'static str) -> Result<i32, Error> {
    read_from.ok_or(Error::NoDocumentToReadAgain(what))
}

impl Purchase {
    /// Whether Corg has the document it read the purchase from, and so
    /// offers to read it again.
    pub fn can_be_read_again(&self) -> bool {
        document_to_read_again(self.read_from_document_id, "purchase").is_ok()
    }
}

impl Return {
    /// Whether Corg has the document it read the return from, and so
    /// offers to read it again.
    pub fn can_be_read_again(&self) -> bool {
        document_to_read_again(self.read_from_document_id, "return").is_ok()
    }
}

/// A purchase line of a new reading.
struct ReadLine {
    details: PurchaseLineDetails,
    /// Only a line of an Online Order has progress.
    progress: Option<Progress>,
    /// Whether the document itself shows that the line is a service.
    is_service: bool,
}

/// What a document is the document of, in words.
fn found_in(document: &Document) -> &'static str {
    match document {
        Document::WarehouseReceipt(receipt) => match receipt.receipt_of {
            ReceiptOf::Purchase => "a Warehouse Purchase",
            ReceiptOf::Return => "a return",
        },
        Document::OnlineOrder(_) => "an Online Order",
    }
}

fn reads_as_something_else<T>(found: &Document, recorded: &str) -> Result<T, Error> {
    Err(Error::NotReadAgain(format!(
        "Corg read the document again and found {}, but this is {recorded}.",
        found_in(found)
    )))
}

/// Refuses a new reading that has another receipt number or order number
/// than what is recorded.
fn check_number(named: &str, found: Option<&str>, recorded: Option<&str>) -> Result<(), Error> {
    match (found, recorded) {
        (Some(found), Some(recorded)) if found != recorded => Err(Error::NotReadAgain(format!(
            "Corg read the document again and found {named} {found}, but {named} {recorded} is recorded."
        ))),
        (Some(found), None) if named == "order number" => Err(Error::NotReadAgain(format!(
            "Corg read the document again and found {named} {found}, but no {named} is recorded."
        ))),
        _ => Ok(()),
    }
}

fn implausible(unreadable: import::Unreadable) -> Error {
    Error::NotReadAgain(unreadable.to_string())
}

/// What a purchase becomes when it is read again: the recorded purchase
/// with the date, the warehouse or order details, the amounts and Needs
/// Review of the new reading, and the lines of the new reading. Refuses a
/// reading of something else than what is recorded.
fn purchase_read_again(
    recorded: purchase::Model,
    read: import::Read,
) -> Result<(purchase::ActiveModel, Vec<ReadLine>), Error> {
    match (recorded.kind, read.document) {
        (Kind::Warehouse, Document::WarehouseReceipt(receipt))
            if receipt.receipt_of == ReceiptOf::Purchase =>
        {
            let found = receipt.receipt_number.as_deref();
            check_number("receipt number", found, recorded.receipt_number.as_deref())?;
            let lines = receipt_lines(&receipt).map_err(implausible)?;
            let review_note = why_review_receipt(&receipt, &read.original);
            let mut purchase: purchase::ActiveModel = recorded.into();
            purchase.purchased_on = Set(receipt.dated);
            purchase.warehouse = Set(receipt.warehouse);
            purchase.order_discount_cents = Set(0);
            purchase.tax_cents = Set(receipt.tax_cents);
            purchase.total_cents = Set(receipt.total_cents);
            if let Some(receipt_number) = receipt.receipt_number {
                purchase.receipt_number = Set(Some(receipt_number));
            }
            purchase.needs_review = Set(review_note.is_some());
            purchase.review_note = Set(review_note);
            let lines = lines.into_iter().zip(&receipt.lines);
            let lines = lines.map(|(details, read)| ReadLine {
                details,
                progress: None,
                is_service: read.is_service,
            });
            Ok((purchase, lines.collect()))
        }
        (Kind::Online, Document::OnlineOrder(order)) => {
            let found = Some(order.order_number.as_str());
            check_number("order number", found, recorded.order_number.as_deref())?;
            let lines = order_lines(&order).map_err(implausible)?;
            let review_note = why_review_order(&order);
            let mut purchase: purchase::ActiveModel = recorded.into();
            purchase.purchased_on = Set(order.ordered_on);
            purchase.order_discount_cents = Set(order.order_discount_cents);
            purchase.shipping_cents = Set(order.shipping_cents);
            purchase.fees_cents = Set(order.fees_cents);
            purchase.tax_cents = Set(order.tax_cents);
            purchase.total_cents = Set(order.total_cents);
            purchase.needs_review = Set(review_note.is_some());
            purchase.review_note = Set(review_note);
            let lines = lines.into_iter().map(|(details, progress)| ReadLine {
                details,
                progress,
                is_service: false,
            });
            Ok((purchase, lines.collect()))
        }
        (Kind::Warehouse, found) => reads_as_something_else(&found, "a Warehouse Purchase"),
        (Kind::Online, found) => reads_as_something_else(&found, "an Online Order"),
    }
}

/// The receipt of a return that a document reads as now. Refuses a
/// reading of something else, or of another receipt.
fn return_read_again<'a>(
    recorded: &returns::Model,
    read: &'a import::Read,
) -> Result<&'a WarehouseReceipt, Error> {
    let receipt = match &read.document {
        Document::WarehouseReceipt(receipt) if receipt.receipt_of == ReceiptOf::Return => receipt,
        found => return reads_as_something_else(found, "a return"),
    };
    let found = receipt.receipt_number.as_deref();
    check_number("receipt number", found, recorded.receipt_number.as_deref())?;
    check_refunds(receipt).map_err(implausible)?;
    Ok(receipt)
}

impl Corg {
    /// Reads an imported purchase again from the document it was read
    /// from, and replaces what is recorded with the new reading: the date,
    /// the warehouse or the order details, the lines with their progress,
    /// the amounts, and Needs Review by the rules of a first import.
    ///
    /// The corrections people made are lost, return lines with a confirmed
    /// match to it become Unmatched, and its Price Adjustments are
    /// removed. That is refused until the person has been told and says
    /// so with `accept`. Products, the membership and the document stay
    /// as they are, and there is no undo.
    ///
    /// Nothing is changed if the document cannot be read, or reads as
    /// something else than what is recorded.
    pub async fn read_purchase_again(&self, id: i32, accept: bool) -> Result<Purchase, Error> {
        let not_in_trash =
            || purchase::Entity::find_by_id(id).filter(purchase::Column::DeletedAt.is_null());
        let recorded = not_in_trash()
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        let document = recorded.read_from_document_id;
        // Reading a photo takes seconds, so nothing is locked meanwhile.
        let read = self.read_document_again(document, "purchase").await?;

        let transaction = self.db.begin().await?;
        // Nobody matches a return line to this purchase while its lines
        // are replaced.
        if !lock_purchase(&transaction, id).await? {
            return Err(Error::NotFound("purchase"));
        }
        let recorded = not_in_trash()
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        if recorded.read_from_document_id != document {
            return Err(changed_meanwhile("purchase"));
        }
        let number_before = recorded.receipt_number.clone();
        let (purchase, lines) = purchase_read_again(recorded, read)?;
        if let Set(Some(receipt_number)) = &purchase.receipt_number
            && number_before.is_none()
        {
            check_number_is_free(&transaction, receipt_number).await?;
        }
        let replaced = lines_of_purchase(&transaction, id).await?;
        let matched = return_line::Entity::find()
            .filter(return_line::Column::PurchaseLineId.is_in(replaced.clone()))
            .all(&transaction)
            .await?;
        let adjustments = price_adjustment::Entity::find()
            .filter(price_adjustment::Column::PurchaseLineId.is_in(replaced.clone()))
            .all(&transaction)
            .await?;
        if !accept {
            let remembered = matches_of_returns_in_trash(&transaction, replaced).await?;
            return Err(Error::ReadAgainNotAccepted {
                what: "purchase",
                confirmed_matches: matched.len(),
                matches_of_returns_in_trash: Some(remembered),
                matches_of_purchases_in_trash: None,
                price_adjustments: Some(adjustments.len()),
            });
        }

        for line in matched {
            unmatch(&transaction, line).await?;
        }
        forget_matches_to_lines(&transaction, replaced.clone()).await?;
        price_adjustments::remove_with_lines(&transaction, replaced).await?;
        purchase_line::Entity::delete_many()
            .filter(purchase_line::Column::PurchaseId.eq(id))
            .exec(&transaction)
            .await?;
        purchase.update(&transaction).await?;
        for (position, line) in lines.iter().enumerate() {
            let product = product_read_again(&transaction, line).await?;
            let mut new = new_line(id, product.id, position, &line.details);
            if let Some(progress) = line.progress {
                progress.set_on(&mut new);
            }
            new.insert(&transaction).await?;
        }
        let purchase = load_purchase(&transaction, id).await?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// Reads an imported return again from the document it was read from,
    /// and replaces what is recorded with the new reading: the date, the
    /// lines, the refund total, and Needs Review by the rules of a first
    /// import. Its return lines are new, so all of them are Unmatched.
    ///
    /// As for a purchase, that is refused until the person says so with
    /// `accept`, and nothing is changed if the document cannot be read or
    /// reads as something else.
    pub async fn read_return_again(&self, id: i32, accept: bool) -> Result<Return, Error> {
        let not_in_trash =
            || returns::Entity::find_by_id(id).filter(returns::Column::DeletedAt.is_null());
        let recorded = not_in_trash()
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("return"))?;
        let document = recorded.read_from_document_id;
        let read = self.read_document_again(document, "return").await?;

        let transaction = self.db.begin().await?;
        if !lock_return(&transaction, id).await? {
            return Err(Error::NotFound("return"));
        }
        let recorded = not_in_trash()
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("return"))?;
        if recorded.read_from_document_id != document {
            return Err(changed_meanwhile("return"));
        }
        let replaced = return_line::Entity::find()
            .filter(return_line::Column::ReturnId.eq(id))
            .all(&transaction)
            .await?;
        // Whoever else is matching to the purchases of these lines waits
        // until their matches are gone.
        let matched_to: Vec<i32> = replaced
            .iter()
            .filter_map(|line| line.purchase_line_id)
            .collect();
        lock_purchases_of_lines(&transaction, matched_to.iter().copied()).await?;
        let receipt = return_read_again(&recorded, &read)?;
        if let Some(receipt_number) = &receipt.receipt_number
            && recorded.receipt_number.is_none()
        {
            check_number_is_free(&transaction, receipt_number).await?;
        }
        let replaced: Vec<i32> = replaced.into_iter().map(|line| line.id).collect();
        // The return is not in Trash, so whatever still remembers a match
        // to one of its lines is a purchase in Trash.
        let remembered = match_before_trash::Entity::find()
            .filter(match_before_trash::Column::ReturnLineId.is_in(replaced.clone()))
            .count(&transaction)
            .await?;
        if !accept {
            return Err(Error::ReadAgainNotAccepted {
                what: "return",
                confirmed_matches: matched_to.len(),
                matches_of_returns_in_trash: None,
                matches_of_purchases_in_trash: Some(remembered as usize),
                price_adjustments: None,
            });
        }

        match_before_trash::Entity::delete_many()
            .filter(match_before_trash::Column::ReturnLineId.is_in(replaced))
            .exec(&transaction)
            .await?;
        return_line::Entity::delete_many()
            .filter(return_line::Column::ReturnId.eq(id))
            .exec(&transaction)
            .await?;
        self.record_return_read_again(&transaction, recorded, receipt, &read.original)
            .await?;
        let a_return = load_return(&transaction, id).await?;
        transaction.commit().await?;
        self.with_suggested_matches(a_return).await
    }

    /// Puts the new reading of a receipt in the place of a return whose
    /// lines have been removed.
    async fn record_return_read_again(
        &self,
        db: &impl ConnectionTrait,
        recorded: returns::Model,
        receipt: &WarehouseReceipt,
        read_from: &import::Original,
    ) -> Result<(), Error> {
        let id = recorded.id;
        let review_note = why_review_receipt(receipt, read_from);
        let mut a_return: returns::ActiveModel = recorded.into();
        a_return.returned_on = Set(receipt.dated);
        a_return.refund_total_cents = Set(receipt.total_cents);
        if let Some(receipt_number) = &receipt.receipt_number {
            a_return.receipt_number = Set(Some(receipt_number.clone()));
        }
        a_return.needs_review = Set(review_note.is_some());
        a_return.review_note = Set(review_note);
        a_return.update(db).await?;
        record_return_lines(db, id, receipt).await
    }

    /// Reads the file of the document that a purchase or return was read
    /// from, as an import reads an upload.
    async fn read_document_again(
        &self,
        document: Option<i32>,
        what: &'static str,
    ) -> Result<import::Read, Error> {
        let document = document_to_read_again(document, what)?;
        let document = document::Entity::find_by_id(document).one(&self.db).await?;
        let contents = match document {
            Some(document) => match fs::read(self.documents.join(&document.stored_as)).await {
                Ok(contents) => Some(contents),
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            },
            None => None,
        };
        let Some(contents) = contents else {
            return Err(Error::NotReadAgain(format!(
                "The file of the document that Corg read this {what} from is not in the document folder."
            )));
        };
        let photo_reader = self.photo_reader();
        let read =
            tokio::task::spawn_blocking(move || import::read(contents, &photo_reader)).await?;
        read.map_err(|unreadable| {
            Error::NotReadAgain(format!(
                "Corg could not read the document of this {what} again. {unreadable}"
            ))
        })
    }
}

fn changed_meanwhile(what: &str) -> Error {
    Error::NotReadAgain(format!(
        "Someone changed the document that this {what} was read from while Corg read it. Try again."
    ))
}

/// Refuses a receipt number that a new reading found where none was
/// recorded, if a purchase or a return already has it, also one in Trash.
async fn check_number_is_free(
    db: &impl ConnectionTrait,
    receipt_number: &str,
) -> Result<(), Error> {
    let purchase = purchase::Entity::find()
        .filter(purchase::Column::ReceiptNumber.eq(receipt_number))
        .one(db)
        .await?;
    let a_return = returns::Entity::find()
        .filter(returns::Column::ReceiptNumber.eq(receipt_number))
        .one(db)
        .await?;
    if purchase.is_some() || a_return.is_some() {
        return Err(Error::NotReadAgain(format!(
            "Corg read the document again and found receipt number {receipt_number}, which another purchase or return already has."
        )));
    }
    Ok(())
}

/// The product of a line of a new reading. A product that Corg already
/// has stays as it is: its name, its category and whether it is a service.
/// A product that is new is a service if the document shows it to be one,
/// as on a first import.
async fn product_read_again(
    db: &impl ConnectionTrait,
    line: &ReadLine,
) -> Result<product::Model, Error> {
    let known = product::Entity::find()
        .filter(product::Column::ItemNumber.eq(&line.details.item_number))
        .one(db)
        .await?;
    if let Some(product) = known {
        return Ok(product);
    }
    let product = product_numbered(db, &line.details.item_number, &line.details.name).await?;
    if !line.is_service || product.is_service {
        return Ok(product);
    }
    let mut product: product::ActiveModel = product.into();
    product.is_service = Set(true);
    Ok(product.update(db).await?)
}
