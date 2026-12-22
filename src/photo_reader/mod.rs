//! Reading the text on a photo of a receipt (ADR 0005).
//!
//! The rest of Corg sees only [`PhotoReader`] and what it returns, so the
//! models and the library that runs them can be replaced, and tests of import
//! can use a stand-in.

mod paddle;
mod settings;
mod text_boxes;

use std::path::PathBuf;

pub use paddle::PaddleReader;

/// A point on the photo, in pixels from its top left corner, once the photo
/// has been turned the right way up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// One line of text found on a photo.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub text: String,
    /// Where the line is: its top left, top right, bottom right and bottom
    /// left corners. A line on a tilted receipt is a tilted rectangle.
    pub corners: [Point; 4],
    /// How sure the reader is of the text, from 0 to 1.
    pub confidence: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum PhotoReadError {
    #[error("the photo-reading models are not installed: {} is missing", .0.display())]
    ModelsNotInstalled(PathBuf),
    #[error("the photo-reading models could not be used: {0}")]
    Models(String),
    #[error("the file could not be read as a JPEG or PNG photo: {0}")]
    NotAPhoto(String),
}

/// Something that reads the text on a photo.
pub trait PhotoReader: Send + Sync {
    /// The lines of text on a JPEG or PNG photo, from the top of the photo
    /// down.
    fn read(&self, photo: &[u8]) -> Result<Vec<TextLine>, PhotoReadError>;
}
