use std::{
    collections::HashMap,
    sync::{Arc, PoisonError},
};

use sea_orm::{ActiveValue::Set, QueryOrder, SqlErr, TransactionTrait, prelude::*};
use serde::Serialize;

use super::{
    Corg, Error,
    documents::{EvidenceOf, MAX_DOCUMENT_BYTES},
    online_orders::Progress,
    purchases::{
        Purchase, PurchaseLineDetails, PurchaseSummary, check_lines, check_order_discount,
        described, invalid, load_purchase, new_line, product_numbered, require_membership,
    },
    returns::{Return, ReturnSummary, load_return},
};
use crate::{
    db::{
        document::MediaType,
        membership, person, product,
        purchase::{self, Kind},
        purchase_line, return_line, returns,
    },
    import::{
        self, Document, OnlineOrder, Original, ReceiptOf, Stage, Unreadable, WarehouseReceipt,
    },
    money,
    photo_reader::PhotoReader,
};

/// What came of importing a document.
#[derive(Serialize)]
pub struct Import {
    pub outcome: Outcome,
    #[serde(flatten)]
    pub imported: Imported,
    /// What importing an Online Order again changed, a sentence for each
    /// purchase line whose progress moved on.
    pub changed: Vec<String>,
    /// Where the document differs from what is recorded and nothing was
    /// changed, a sentence for each difference.
    pub left_alone: Vec<String>,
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
    /// The purchase is new. It may Need Review.
    Imported,
    /// The purchase was recorded before. Nothing was changed.
    AlreadyImported,
    /// The document was imported before and its purchase or return is in
    /// Trash, where it can be restored. Nothing was changed.
    InTrash,
    /// The Online Order was recorded before. Its progress has moved on.
    Updated,
}

/// What a person must check before it counts.
#[derive(Serialize)]
pub struct NeedsReview {
    pub purchases: Vec<PurchaseSummary>,
    pub returns: Vec<ReturnSummary>,
}

/// How far a printed amount is from the one found, in words.
fn difference(printed: i64, found: i64) -> String {
    let more_or_less = if printed > found { "more" } else { "less" };
    format!(
        "${} {more_or_less}",
        money::dollars((printed - found).abs())
    )
}

/// Why a receipt does not add up to what it prints, if it does not.
fn why_review(receipt: &WarehouseReceipt) -> Option<String> {
    let (a_line, the_lines) = match receipt.receipt_of {
        ReceiptOf::Purchase => ("purchase line", "purchase lines"),
        ReceiptOf::Return => ("return line", "return lines"),
    };
    let lines: i64 = receipt
        .lines
        .iter()
        .map(|line| line.price_cents - line.discount_cents)
        .sum();
    let mut notes = Vec::new();
    if receipt.unapplied_discount_cents > 0 {
        notes.push(format!(
            "A discount of ${} has an item number that is not on the receipt, so Corg did not subtract it from any {a_line}.",
            money::dollars(receipt.unapplied_discount_cents)
        ));
    }
    if let Some(subtotal) = receipt.subtotal_cents
        && subtotal != lines
    {
        notes.push(format!(
            "The sum of the {the_lines} after their discounts is ${}, but the receipt shows a subtotal of ${}: {}.",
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
            "The sum of the {named} and the tax is ${}, but the receipt shows a total of ${}: {}.",
            money::dollars(with_tax),
            money::dollars(receipt.total_cents),
            difference(receipt.total_cents, with_tax)
        ));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// Why the purchase or return read from a receipt Needs Review, if it does:
/// it was read from a photo, or it does not add up.
pub(super) fn why_review_receipt(
    receipt: &WarehouseReceipt,
    original: &Original,
) -> Option<String> {
    let mut notes = Vec::new();
    if original.is_photo() {
        notes.push("Corg read it from a photo. Compare each line with the photo.".to_owned());
        if receipt.receipt_number.is_none() {
            notes.push(
                "Corg did not find the number below the barcode, so it cannot identify this receipt if you import it again."
                    .to_owned(),
            );
        }
    }
    notes.extend(why_review(receipt));
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// Why an Online Order does not add up to what its document prints, if it
/// does not. A Cancelled line is printed but not charged.
pub(super) fn why_review_order(order: &OnlineOrder) -> Option<String> {
    let lines: i64 = order
        .lines
        .iter()
        .filter(|line| line.stage != Some(Stage::Cancelled))
        .map(|line| line.price_cents)
        .sum();
    let mut notes = Vec::new();
    if let Some(subtotal) = order.subtotal_cents
        && subtotal != lines
    {
        notes.push(format!(
            "The sum of the purchase lines that are not Cancelled is ${}, but the order shows a subtotal of ${}: {}.",
            money::dollars(lines),
            money::dollars(subtotal),
            difference(subtotal, lines)
        ));
    }
    let (before, named) = match order.subtotal_cents {
        Some(subtotal) => (subtotal, "subtotal"),
        None => (lines, "purchase lines"),
    };
    let charged = before - order.order_discount_cents
        + order.shipping_cents
        + order.fees_cents
        + order.tax_cents;
    if charged != order.total_cents {
        notes.push(format!(
            "The {named} minus the discount on the order, plus shipping, fees and tax, is ${}, but the order shows a total of ${}: {}.",
            money::dollars(charged),
            money::dollars(order.total_cents),
            difference(order.total_cents, charged)
        ));
    }
    for line in order.lines.iter().filter(|line| line.stage.is_none()) {
        notes.push(format!(
            "The document does not give the progress of the purchase line for item number {}, so Corg recorded it as Ordered.",
            line.item_number
        ));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// The purchase lines that a receipt prints, as Corg records them.
pub(super) fn receipt_lines(
    receipt: &WarehouseReceipt,
) -> Result<Vec<PurchaseLineDetails>, Unreadable> {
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
    Ok(lines)
}

/// The purchase lines that the document of an Online Order shows, each
/// with its progress, as Corg records them.
pub(super) fn order_lines(
    order: &OnlineOrder,
) -> Result<Vec<(PurchaseLineDetails, Option<Progress>)>, Unreadable> {
    let mut lines: Vec<PurchaseLineDetails> = order
        .lines
        .iter()
        .map(|line| PurchaseLineDetails {
            id: None,
            item_number: line.item_number.clone(),
            name: line.name.clone(),
            quantity: line.quantity,
            price_cents: line.price_cents,
            discount_cents: 0,
        })
        .collect();
    check_lines(&mut lines)
        .and_then(|()| check_order_discount(order.order_discount_cents, &lines))
        .map_err(|error| Unreadable::Implausible(error.to_string()))?;
    let lines = lines.into_iter().zip(&order.lines).map(|(line, read)| {
        let stage = read.stage.unwrap_or(Stage::Ordered);
        let progress = Progress::all(line.quantity, stage);
        (line, Some(progress))
    });
    Ok(lines.collect())
}

/// Records the lines of a receipt as the return lines of a return, in
/// the order of the receipt and all Unmatched. The refund of a line is
/// its price less its discount.
pub(super) async fn record_return_lines(
    db: &impl ConnectionTrait,
    return_id: i32,
    receipt: &WarehouseReceipt,
) -> Result<(), Error> {
    for (position, line) in receipt.lines.iter().enumerate() {
        let product = product_numbered(db, &line.item_number, &line.name).await?;
        return_line::ActiveModel {
            return_id: Set(return_id),
            product_id: Set(product.id),
            position: Set(position as i32),
            quantity: Set(line.quantity),
            refund_cents: Set(line.price_cents - line.discount_cents),
            ..Default::default()
        }
        .insert(db)
        .await?;
    }
    Ok(())
}

/// Refuses the receipt of a return that gives back less than nothing for
/// a line.
pub(super) fn check_refunds(receipt: &WarehouseReceipt) -> Result<(), Unreadable> {
    for line in &receipt.lines {
        if line.discount_cents > line.price_cents {
            let why = format!(
                "the refund for item number {} would be less than zero.",
                line.item_number
            );
            return Err(Unreadable::Implausible(why));
        }
    }
    Ok(())
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::Ordered => "Ordered",
            Self::Shipped => "Shipped",
            Self::Delivered => "Delivered",
            Self::Cancelled => "Cancelled",
        }
    }
}

impl Progress {
    /// A line's whole quantity at one stage.
    fn all(quantity: i32, stage: Stage) -> Self {
        let mut progress = Self::default();
        match stage {
            Stage::Ordered => progress.ordered = quantity,
            Stage::Shipped => progress.shipped = quantity,
            Stage::Delivered => progress.delivered = quantity,
            Stage::Cancelled => progress.cancelled = quantity,
        }
        progress
    }

    /// The progress once a document says the whole line is at a stage.
    /// Progress only moves on: what is Ordered can become anything, what is
    /// Shipped can be Delivered or Cancelled, and what is Delivered or
    /// Cancelled stays so.
    fn moved_on_to(self, stage: Stage) -> Self {
        let mut progress = self;
        match stage {
            Stage::Ordered => {}
            Stage::Shipped => {
                progress.shipped += progress.ordered;
                progress.ordered = 0;
            }
            Stage::Delivered => {
                progress.delivered += progress.ordered + progress.shipped;
                (progress.ordered, progress.shipped) = (0, 0);
            }
            Stage::Cancelled => {
                progress.cancelled += progress.ordered + progress.shipped;
                (progress.ordered, progress.shipped) = (0, 0);
            }
        }
        progress
    }

    /// The progress in words, such as "1 Ordered, 2 Shipped".
    fn in_words(self) -> String {
        let stages = [
            (self.ordered, Stage::Ordered),
            (self.shipped, Stage::Shipped),
            (self.delivered, Stage::Delivered),
            (self.cancelled, Stage::Cancelled),
        ];
        let words: Vec<String> = stages
            .into_iter()
            .filter(|(quantity, _)| *quantity > 0)
            .map(|(quantity, stage)| format!("{quantity} {}", stage.name()))
            .collect();
        words.join(", ")
    }
}

impl Corg {
    /// Reads a purchase from an uploaded document and records it, with the
    /// upload as its document. This is the one way in for every import.
    ///
    /// A purchase or return whose lines do not add up to the printed total
    /// Needs Review. A receipt that was imported before changes nothing. An
    /// Online Order that is already recorded has its progress moved on.
    pub async fn import_document(
        &self,
        added_by: &person::Model,
        membership_id: Option<i32>,
        name: &str,
        contents: Vec<u8>,
    ) -> Result<Import, Error> {
        if contents.is_empty() {
            return invalid("Select a file to import.");
        }
        if contents.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::DocumentTooLarge);
        }
        // Reading a photo takes seconds: like parsing, it runs where it does
        // not hold up other people's requests.
        let photo_reader = self.photo_reader();
        let read =
            tokio::task::spawn_blocking(move || import::read(contents, &photo_reader)).await??;
        // What was permanently removed is new to Corg again.
        self.remove_expired_from_trash().await?;
        let original = read.original;
        match read.document {
            Document::WarehouseReceipt(receipt) => match receipt.receipt_of {
                ReceiptOf::Purchase => {
                    self.import_receipt(added_by, membership_id, name, receipt, original)
                        .await
                }
                ReceiptOf::Return => {
                    self.import_return(added_by, membership_id, name, receipt, original)
                        .await
                }
            },
            Document::OnlineOrder(order) => {
                self.import_order(added_by, membership_id, name, order, original)
                    .await
            }
        }
    }

    /// Gives the photo reader, opening it on the installed models the
    /// first time. Call what this returns where waiting does no harm.
    pub(super) fn photo_reader(
        &self,
    ) -> impl Fn() -> Result<Arc<dyn PhotoReader>, Unreadable> + Send + 'static {
        let models = self.photo_models.clone();
        let open = self.open_photo_reader.clone();
        let kept = self.photo_reader.clone();
        move || {
            if !models.are_installed() {
                return Err(Unreadable::PhotoReadingNotSetUp);
            }
            let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(reader) = &*kept {
                return Ok(reader.clone());
            }
            let reader = open(models.folder())?;
            *kept = Some(reader.clone());
            Ok(reader)
        }
    }

    /// Marks as a service the product of each line that its receipt shows
    /// to be one, so that the line never counts as Kept.
    async fn mark_services(&self, receipt: &WarehouseReceipt) -> Result<(), Error> {
        for line in receipt.lines.iter().filter(|line| line.is_service) {
            let product = product_numbered(&self.db, &line.item_number, &line.name).await?;
            if !product.is_service {
                let mut product: product::ActiveModel = product.into();
                product.is_service = Set(true);
                product.update(&self.db).await?;
            }
        }
        Ok(())
    }

    async fn import_receipt(
        &self,
        added_by: &person::Model,
        membership_id: Option<i32>,
        name: &str,
        receipt: WarehouseReceipt,
        original: Original,
    ) -> Result<Import, Error> {
        if let Some(receipt_number) = &receipt.receipt_number
            && let Some(purchase) = self.imported_before(receipt_number).await?
        {
            return Ok(purchase);
        }
        self.mark_services(&receipt).await?;

        let lines = receipt_lines(&receipt)?;
        let review_note = why_review_receipt(&receipt, &original);
        let membership_id = self.membership_of_import(membership_id).await?;
        let purchase = purchase::ActiveModel {
            kind: Set(Kind::Warehouse),
            purchased_on: Set(receipt.dated),
            warehouse: Set(receipt.warehouse),
            membership_id: Set(membership_id),
            tax_cents: Set(receipt.tax_cents),
            total_cents: Set(receipt.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            receipt_number: Set(receipt.receipt_number.clone()),
            needs_review: Set(review_note.is_some()),
            review_note: Set(review_note),
            ..Default::default()
        };
        let lines: Vec<_> = lines.into_iter().map(|line| (line, None)).collect();
        match self
            .record_import(added_by, name, original, purchase, &lines)
            .await?
        {
            Ok(purchase) => Ok(Import::new(purchase)),
            // Someone else imported the same receipt just now.
            Err(taken) => {
                let before = match &receipt.receipt_number {
                    Some(receipt_number) => self.imported_before(receipt_number).await?,
                    None => None,
                };
                before.ok_or(taken.into())
            }
        }
    }

    async fn import_order(
        &self,
        added_by: &person::Model,
        membership_id: Option<i32>,
        name: &str,
        order: OnlineOrder,
        original: Original,
    ) -> Result<Import, Error> {
        if let Some(recorded) = self.order_numbered(&order.order_number).await? {
            return self
                .import_order_again(added_by, name, recorded, &order, original)
                .await;
        }

        let lines = order_lines(&order)?;
        let review_note = why_review_order(&order);
        let membership_id = self.membership_of_import(membership_id).await?;
        let purchase = purchase::ActiveModel {
            kind: Set(Kind::Online),
            purchased_on: Set(order.ordered_on),
            warehouse: Set(String::new()),
            order_number: Set(Some(order.order_number.clone())),
            membership_id: Set(membership_id),
            order_discount_cents: Set(order.order_discount_cents),
            shipping_cents: Set(order.shipping_cents),
            fees_cents: Set(order.fees_cents),
            tax_cents: Set(order.tax_cents),
            total_cents: Set(order.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            needs_review: Set(review_note.is_some()),
            review_note: Set(review_note),
            ..Default::default()
        };
        match self
            .record_import(added_by, name, original.clone(), purchase, &lines)
            .await?
        {
            Ok(purchase) => Ok(Import::new(purchase)),
            // Someone else recorded the same order just now.
            Err(taken) => match self.order_numbered(&order.order_number).await? {
                Some(recorded) => {
                    self.import_order_again(added_by, name, recorded, &order, original)
                        .await
                }
                None => Err(taken.into()),
            },
        }
    }

    /// Records the return that a receipt was read as, with the upload as
    /// its document. Its lines start Unmatched, so it changes nothing about
    /// what is Kept.
    async fn import_return(
        &self,
        added_by: &person::Model,
        membership_id: Option<i32>,
        name: &str,
        receipt: WarehouseReceipt,
        original: Original,
    ) -> Result<Import, Error> {
        if let Some(receipt_number) = &receipt.receipt_number
            && let Some(a_return) = self.return_imported_before(receipt_number).await?
        {
            return Ok(a_return);
        }
        check_refunds(&receipt)?;
        let review_note = why_review_receipt(&receipt, &original);
        let membership_id = self.membership_of_import(membership_id).await?;

        let transaction = self.db.begin().await?;
        let a_return = returns::ActiveModel {
            returned_on: Set(receipt.dated),
            membership_id: Set(membership_id),
            refund_total_cents: Set(receipt.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            receipt_number: Set(receipt.receipt_number.clone()),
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
                let before = match &receipt.receipt_number {
                    Some(receipt_number) if taken => {
                        self.return_imported_before(receipt_number).await?
                    }
                    _ => None,
                };
                return before.ok_or(error.into());
            }
        };
        record_return_lines(&transaction, a_return.id, &receipt).await?;
        let (media_type, original) = original.kept();
        let document = self
            .store_document_read_from(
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
                self.set_aside_document_file(&document).await;
                return Err(error);
            }
        };
        match recorded {
            Ok(a_return) => Ok(Import::first(Imported::Return(Box::new(a_return)))),
            Err(error) => {
                self.set_aside_document_file(&document).await;
                Err(error.into())
            }
        }
    }

    /// Records a purchase that was read from a document, with its lines and
    /// with the upload as its document. The lines of an Online Order come
    /// with their progress.
    ///
    /// Gives the database's refusal if another purchase already has the
    /// receipt number or the order number.
    async fn record_import(
        &self,
        added_by: &person::Model,
        name: &str,
        original: Original,
        purchase: purchase::ActiveModel,
        lines: &[(PurchaseLineDetails, Option<Progress>)],
    ) -> Result<Result<Purchase, DbErr>, Error> {
        let transaction = self.db.begin().await?;
        let purchase = match purchase.insert(&transaction).await {
            Ok(purchase) => purchase,
            Err(error) => {
                return match error.sql_err() {
                    Some(SqlErr::UniqueConstraintViolation(_)) => Ok(Err(error)),
                    _ => Err(error.into()),
                };
            }
        };
        for (position, (line, progress)) in lines.iter().enumerate() {
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            let mut line = new_line(purchase.id, product.id, position, line);
            if let Some(progress) = progress {
                progress.set_on(&mut line);
            }
            line.insert(&transaction).await?;
        }
        let (media_type, original) = original.kept();
        let document = self
            .store_document_read_from(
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
                self.set_aside_document_file(&document).await;
                return Err(error);
            }
        };
        match recorded {
            Ok(purchase) => Ok(Ok(purchase)),
            Err(error) => {
                self.set_aside_document_file(&document).await;
                Err(error.into())
            }
        }
    }

    /// Moves on the progress of an Online Order that is already recorded,
    /// as far as a newer document of it says. The document is kept with the
    /// order if it changed anything.
    ///
    /// Nothing else about the order is changed, and progress is never moved
    /// back, so what a person corrected stays unless the document is further
    /// on. Whatever is changed or left as it is, the result says so.
    async fn import_order_again(
        &self,
        added_by: &person::Model,
        name: &str,
        recorded: purchase::Model,
        order: &OnlineOrder,
        original: Original,
    ) -> Result<Import, Error> {
        // An order in Trash is not moved on: the person decides whether to
        // restore it.
        if recorded.deleted_at.is_some() {
            return Ok(Import {
                outcome: Outcome::InTrash,
                imported: Imported::Purchase(Box::new(described(&self.db, recorded).await?)),
                changed: Vec::new(),
                left_alone: Vec::new(),
            });
        }
        let transaction = self.db.begin().await?;
        let mut lines: Vec<Option<purchase_line::Model>> = purchase_line::Entity::find()
            .filter(purchase_line::Column::PurchaseId.eq(recorded.id))
            .order_by_asc(purchase_line::Column::Position)
            .order_by_asc(purchase_line::Column::Id)
            .all(&transaction)
            .await?
            .into_iter()
            .map(Some)
            .collect();
        let products: HashMap<i32, product::Model> = product::Entity::find()
            .filter(product::Column::Id.is_in(lines.iter().flatten().map(|line| line.product_id)))
            .all(&transaction)
            .await?
            .into_iter()
            .map(|product| (product.id, product))
            .collect();
        let item_number = |line: &purchase_line::Model| {
            products
                .get(&line.product_id)
                .map_or("", |product| product.item_number.as_str())
        };

        let mut changed = Vec::new();
        let mut left_alone = Vec::new();
        for read in &order.lines {
            // The same item can be on an order more than once.
            let line = lines.iter_mut().find(|line| {
                line.as_ref().is_some_and(|line| {
                    item_number(line) == read.item_number && line.quantity == read.quantity
                })
            });
            let Some(line) = line.and_then(Option::take) else {
                left_alone.push(format!(
                    "The document has {} of item number {}, {}. The recorded order does not have that purchase line, and Corg did not add it.",
                    read.quantity, read.item_number, read.name
                ));
                continue;
            };
            let Some(stage) = read.stage else {
                continue;
            };
            let named = match products.get(&line.product_id) {
                Some(product) => format!("Item number {}, {}", product.item_number, product.name),
                None => format!("Item number {}", read.item_number),
            };
            let before = Progress::of(&line);
            let after = before.moved_on_to(stage);
            if after != Progress::all(line.quantity, stage) {
                left_alone.push(format!(
                    "{named}, stays {}: the document says {}, and Corg never moves progress back.",
                    after.in_words(),
                    stage.name()
                ));
            }
            if after != before {
                changed.push(format!(
                    "{named}, was {} and is now {}.",
                    before.in_words(),
                    after.in_words()
                ));
                let mut line: purchase_line::ActiveModel = line.into();
                after.set_on(&mut line);
                line.update(&transaction).await?;
            }
        }
        for line in lines.iter().flatten() {
            left_alone.push(format!(
                "The recorded order has {} of item number {}, and the document does not. Corg did not change it.",
                line.quantity,
                item_number(line)
            ));
        }
        if order.total_cents != recorded.total_cents {
            left_alone.push(format!(
                "The document shows a total of ${}, but the recorded order has a total of ${}. Corg did not change it.",
                money::dollars(order.total_cents),
                money::dollars(recorded.total_cents)
            ));
        }

        if changed.is_empty() {
            drop(transaction);
            return Ok(Import {
                outcome: Outcome::AlreadyImported,
                imported: Imported::Purchase(Box::new(load_purchase(&self.db, recorded.id).await?)),
                changed,
                left_alone,
            });
        }
        let (media_type, original) = original.kept();
        let document = self
            .store_document_read_from(
                &transaction,
                added_by,
                EvidenceOf::Purchase(recorded.id),
                name,
                media_type,
                original,
            )
            .await?;
        let updated = match load_purchase(&transaction, recorded.id).await {
            Ok(purchase) => transaction.commit().await.map(|()| purchase),
            Err(error) => {
                self.set_aside_document_file(&document).await;
                return Err(error);
            }
        };
        match updated {
            Ok(purchase) => Ok(Import {
                outcome: Outcome::Updated,
                imported: Imported::Purchase(Box::new(purchase)),
                changed,
                left_alone,
            }),
            Err(error) => {
                self.set_aside_document_file(&document).await;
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
            .filter(returns::Column::DeletedAt.is_null())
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
            .filter(purchase::Column::DeletedAt.is_null())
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
                outcome: match purchase.deleted_at {
                    Some(_) => Outcome::InTrash,
                    None => Outcome::AlreadyImported,
                },
                imported: Imported::Purchase(Box::new(described(&self.db, purchase).await?)),
                changed: Vec::new(),
                left_alone: Vec::new(),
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
                outcome: match a_return.deleted_at {
                    Some(_) => Outcome::InTrash,
                    None => Outcome::AlreadyImported,
                },
                imported: Imported::Return(Box::new(
                    super::returns::described(&self.db, a_return).await?,
                )),
                changed: Vec::new(),
                left_alone: Vec::new(),
            }),
            None => None,
        })
    }

    /// The Online Order with an order number, however it was recorded.
    async fn order_numbered(&self, order_number: &str) -> Result<Option<purchase::Model>, Error> {
        Ok(purchase::Entity::find()
            .filter(purchase::Column::OrderNumber.eq(order_number))
            .one(&self.db)
            .await?)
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
            _ => invalid("Select the membership of the purchase."),
        }
    }
}

impl Import {
    /// A purchase that was not recorded before.
    fn new(purchase: Purchase) -> Self {
        Self::first(Imported::Purchase(Box::new(purchase)))
    }

    /// A purchase or return that was not recorded before.
    fn first(imported: Imported) -> Self {
        Self {
            outcome: Outcome::Imported,
            imported,
            changed: Vec::new(),
            left_alone: Vec::new(),
        }
    }
}

impl Original {
    /// The upload as its document: what kind it is, and its contents.
    fn kept(self) -> (MediaType, Vec<u8>) {
        match self {
            Self::Pdf(pdf) => (MediaType::Pdf, pdf),
            Self::SavedPage(page) => (MediaType::Html, page),
            Self::Jpeg(photo) => (MediaType::Jpeg, photo),
            Self::Png(photo) => (MediaType::Png, photo),
        }
    }
}
