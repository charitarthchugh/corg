//! The text of a PDF. Only this file knows which crate reads it, so that
//! the crate can be replaced.

use std::panic;

/// The text of a PDF in reading order, or nothing if it cannot be read.
pub fn read(pdf: &[u8]) -> Option<String> {
    // pdf-extract panics on some damaged files.
    panic::catch_unwind(|| pdf_extract::extract_text_from_mem(pdf))
        .ok()?
        .ok()
}
