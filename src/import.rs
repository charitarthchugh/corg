//! Reading purchases out of the documents a person uploads. Each layout
//! Corg supports has a parser, and every parser gives the same result.
//! Whether that result counts is not decided here.

mod online_order;
mod pdf_text;
mod saved_page;
mod warehouse_receipt;

use chrono::NaiveDate;

/// What a warehouse receipt is the receipt of.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReceiptOf {
    Purchase,
    Return,
}

/// A Warehouse Purchase, or a return made in a warehouse, as its receipt
/// prints it. Amounts are whole cents. The receipt of a return prints a
/// minus after every amount: here they are what was given back, without it.
#[derive(Debug, PartialEq, Eq)]
pub struct WarehouseReceipt {
    pub receipt_of: ReceiptOf,
    /// The number under the barcode. No two receipts share one.
    pub receipt_number: String,
    pub warehouse: String,
    pub purchased_on: NaiveDate,
    pub lines: Vec<ReceiptLine>,
    /// Discounts that name an item the receipt has no line for.
    pub unapplied_discount_cents: i64,
    pub subtotal_cents: Option<i64>,
    pub tax_cents: i64,
    pub total_cents: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReceiptLine {
    pub item_number: String,
    /// The name as printed, without the asterisks around some names.
    pub name: String,
    pub quantity: i32,
    /// The price of the whole quantity, before its discounts.
    pub price_cents: i64,
    /// The discounts printed for this line's item, in all.
    pub discount_cents: i64,
}

/// An Online Order as its details page shows it. Amounts are whole cents.
#[derive(Debug, PartialEq, Eq)]
pub struct OnlineOrder {
    pub order_number: String,
    pub ordered_on: NaiveDate,
    pub lines: Vec<OrderLine>,
    pub subtotal_cents: Option<i64>,
    pub order_discount_cents: i64,
    pub shipping_cents: i64,
    pub fees_cents: i64,
    pub tax_cents: i64,
    pub total_cents: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OrderLine {
    pub item_number: String,
    pub name: String,
    pub quantity: i32,
    /// The price of the whole quantity.
    pub price_cents: i64,
    /// Where the line's shipment is, if the document says so in words
    /// that Corg knows.
    pub stage: Option<Stage>,
}

/// A stage of an Online Order's progress.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Ordered,
    Shipped,
    Delivered,
    Cancelled,
}

/// The purchase a document records.
#[derive(Debug, PartialEq, Eq)]
pub enum Document {
    WarehouseReceipt(WarehouseReceipt),
    OnlineOrder(OnlineOrder),
}

/// What was read from an upload, and the file to keep as its document.
pub struct Read {
    pub document: Document,
    pub original: Original,
}

/// The upload as it is kept.
#[derive(Clone)]
pub enum Original {
    Pdf(Vec<u8>),
    /// A saved page, without its scripts and without anything that looks
    /// like a login token.
    SavedPage(Vec<u8>),
}

/// Why an upload could not be read. Each says what a person can do.
#[derive(Debug, thiserror::Error)]
pub enum Unreadable {
    #[error("This file is not a PDF or a saved Costco page.")]
    NotADocument,
    #[error("Corg cannot read a purchase from a photo yet.")]
    Photo,
    #[error("Corg could not read this PDF. It may be damaged, protected, or a scan without text.")]
    Pdf,
    #[error(
        "Corg did not find a warehouse receipt or the details of an online order in this document. On costco.com, open the receipt with View Receipt, or open the order with View Order Details, before you save the page or print it to a PDF."
    )]
    NotAReceipt,
    #[error("Corg found a warehouse receipt but could not read its {0}.")]
    Incomplete(&'static str),
    #[error("Corg found an online order but could not read its {0}.")]
    IncompleteOrder(&'static str),
    /// The document was read, but what it says cannot be a purchase or a
    /// return.
    #[error("Corg read the document, but it cannot be right: {0}")]
    Implausible(String),
}

/// Reads an uploaded document. What it is, is judged by its contents.
///
/// This parses a whole file, so call it where it does not hold up other
/// requests.
pub fn read(upload: Vec<u8>) -> Result<Read, Unreadable> {
    if upload.starts_with(b"%PDF-") {
        let text = pdf_text::read(&upload).ok_or(Unreadable::Pdf)?;
        let document = match online_order::from_pdf_text(&text)? {
            Some(order) => Document::OnlineOrder(order),
            None => Document::WarehouseReceipt(warehouse_receipt::from_pdf_text(&text)?),
        };
        return Ok(Read {
            document,
            original: Original::Pdf(upload),
        });
    }
    if upload.starts_with(&[0xFF, 0xD8, 0xFF]) || upload.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(Unreadable::Photo);
    }
    let page = std::str::from_utf8(&upload).map_err(|_| Unreadable::NotADocument)?;
    if !saved_page::is_page(page) {
        return Err(Unreadable::NotADocument);
    }
    let document = match online_order::from_page(page)? {
        Some(order) => Document::OnlineOrder(order),
        None => Document::WarehouseReceipt(warehouse_receipt::from_page(page)?),
    };
    Ok(Read {
        document,
        original: Original::SavedPage(saved_page::without_secrets(page).into_bytes()),
    })
}
