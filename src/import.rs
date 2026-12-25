//! Reading purchases out of the documents a person uploads. Each layout
//! Corg supports has a parser, and every parser gives the same result.
//! Whether that result counts is not decided here.

mod online_order;
mod pdf_text;
mod photo;
mod saved_page;
mod warehouse_receipt;

use std::sync::Arc;

use chrono::NaiveDate;

use crate::photo_reader::{PhotoReadError, PhotoReader};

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
    /// The number under the barcode. No two receipts share one. A photo
    /// does not always show it.
    pub receipt_number: Option<String>,
    /// Empty if a photo does not show it.
    pub warehouse: String,
    /// The date the receipt prints: when the purchase was made, or when the
    /// goods were returned.
    pub dated: NaiveDate,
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
    /// Whether the receipt itself shows that the line is a service, as the
    /// receipt of a fuel station does.
    pub is_service: bool,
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
    /// A photo of a paper receipt, as it was uploaded.
    Jpeg(Vec<u8>),
    Png(Vec<u8>),
}

impl Original {
    /// Whether the purchase or return was read from a photo.
    pub fn is_photo(&self) -> bool {
        matches!(self, Self::Jpeg(_) | Self::Png(_))
    }
}

/// Why an upload could not be read. Each says what a person can do.
#[derive(Debug, thiserror::Error)]
pub enum Unreadable {
    #[error("This file is not a PDF, a saved Costco page, or a JPEG or PNG photo of a receipt.")]
    NotADocument,
    #[error(
        "Corg cannot read this photo, because the photo-reading models are not installed. The Owner can download them in Settings. Until then, you can attach a photo as a document to a purchase or return."
    )]
    PhotoReadingNotSetUp,
    #[error(
        "Corg cannot read a HEIC photo. Convert it to a JPEG and import the JPEG. On an iPhone, share the photo to Files and select JPEG in Options. Or set Settings, Camera, Formats to Most Compatible before you take the photo. On a Mac, open the photo in Preview and select File, Export, JPEG."
    )]
    Heic,
    #[error("Corg could not open this photo. It is possibly damaged.")]
    DamagedPhoto,
    #[error("Corg could not use its photo-reading models. The server log has the details.")]
    PhotoReader,
    #[error(
        "Corg read this photo but did not find a warehouse receipt on it. Put the receipt flat and get all of it in the photo, in good light."
    )]
    NoReceiptOnPhoto,
    #[error(
        "Corg could not read this PDF. It is possibly damaged, protected, or a scan without text."
    )]
    Pdf,
    #[error(
        "Corg did not find a warehouse receipt or the details of an online order in this document. On costco.com, open the receipt with View Receipt, or open the order with View Order Details. Then save the page or print it to a PDF."
    )]
    NotAReceipt,
    #[error("Corg found a warehouse receipt but could not read its {0}.")]
    Incomplete(&'static str),
    #[error("Corg found an online order but could not read its {0}.")]
    IncompleteOrder(&'static str),
    /// The document was read, but what it says cannot be a purchase or a
    /// return.
    #[error("Corg read the document, but it cannot be correct: {0}")]
    Implausible(String),
}

impl From<PhotoReadError> for Unreadable {
    fn from(error: PhotoReadError) -> Self {
        match error {
            PhotoReadError::ModelsNotInstalled(_) => Self::PhotoReadingNotSetUp,
            PhotoReadError::NotAPhoto(_) => Self::DamagedPhoto,
            PhotoReadError::Models(_) => {
                tracing::error!("{error}");
                Self::PhotoReader
            }
        }
    }
}

/// Whether a file is a HEIC photo, as an iPhone takes unless told otherwise.
fn is_heic(upload: &[u8]) -> bool {
    const BRANDS: [&[u8]; 10] = [
        b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1", b"msf1",
    ];
    upload.get(4..8) == Some(b"ftyp") && upload.get(8..12).is_some_and(|b| BRANDS.contains(&b))
}

/// Gives the installation's photo reader, or says why a photo cannot be
/// read.
pub type OpenPhotoReader<'a> = dyn Fn() -> Result<Arc<dyn PhotoReader>, Unreadable> + 'a;

/// Reads an uploaded document. What it is, is judged by its contents. A
/// photo is read with `photo_reader`, which is asked for only then.
///
/// This parses a whole file and reading a photo takes seconds, so call it
/// where it does not hold up other requests.
pub fn read(upload: Vec<u8>, photo_reader: &OpenPhotoReader) -> Result<Read, Unreadable> {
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
    if is_heic(&upload) {
        return Err(Unreadable::Heic);
    }
    let is_jpeg = upload.starts_with(&[0xFF, 0xD8, 0xFF]);
    if is_jpeg || upload.starts_with(b"\x89PNG\r\n\x1a\n") {
        let found = photo_reader()?.read(&upload)?;
        let receipt = photo::from_text_lines(&found)?;
        return Ok(Read {
            document: Document::WarehouseReceipt(receipt),
            original: if is_jpeg {
                Original::Jpeg(upload)
            } else {
                Original::Png(upload)
            },
        });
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
