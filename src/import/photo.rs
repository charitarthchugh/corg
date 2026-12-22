//! A warehouse receipt as the photo reader finds it on a photo of the
//! paper.
//!
//! The reader gives pieces of text with their positions: an item number and
//! name is one piece and its price another, and their order says little.
//! The pieces are put back into the rows printed on the receipt by where
//! they are, and the rows are then read like those of any other receipt.

use chrono::NaiveDate;

use super::{
    ReceiptOf, Unreadable, WarehouseReceipt,
    warehouse_receipt::{amount, is_receipt_number, is_refunded, lines, words},
};
use crate::photo_reader::TextLine;

/// A piece of text and where it is on the photo.
struct Placed<'a> {
    text: &'a str,
    left: f32,
    /// Its middle.
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    /// How far the text goes down for each pixel it goes right. A receipt
    /// is seldom photographed quite level.
    slope: f32,
}

impl<'a> Placed<'a> {
    fn of(line: &'a TextLine) -> Self {
        let [top_left, top_right, bottom_right, bottom_left] = line.corners;
        let width = ((top_right.x - top_left.x) + (bottom_right.x - bottom_left.x)) / 2.0;
        let fall = ((top_right.y - top_left.y) + (bottom_right.y - bottom_left.y)) / 2.0;
        Self {
            text: &line.text,
            left: top_left.x.min(bottom_left.x),
            x: line.corners.iter().map(|corner| corner.x).sum::<f32>() / 4.0,
            y: line.corners.iter().map(|corner| corner.y).sum::<f32>() / 4.0,
            width,
            height: ((bottom_left.y - top_left.y) + (bottom_right.y - top_right.y)) / 2.0,
            slope: if width > 0.0 { fall / width } else { 0.0 },
        }
    }

    /// How far down the middle of this text's row is at `x`.
    fn level_at(&self, x: f32) -> f32 {
        self.y + self.slope * (x - self.x)
    }

    /// Whether two pieces are printed on the same row: one lies where the
    /// other's row passes. The wider piece shows better how the row runs.
    fn is_beside(&self, other: &Self) -> bool {
        let (wider, narrower) = if self.width >= other.width {
            (self, other)
        } else {
            (other, self)
        };
        let apart = (wider.level_at(narrower.x) - narrower.y).abs();
        apart < self.height.min(other.height) / 2.0
    }
}

/// The rows printed on the receipt, from the top down, each with its
/// pieces from left to right.
fn rows(found: &[TextLine]) -> Vec<String> {
    let placed: Vec<Placed> = found.iter().map(Placed::of).collect();
    if placed.is_empty() {
        return Vec::new();
    }
    // Which row each piece is on: pieces beside each other share one.
    let mut row_of: Vec<usize> = (0..placed.len()).collect();
    for (later, piece) in placed.iter().enumerate() {
        for earlier in 0..later {
            if piece.is_beside(&placed[earlier]) {
                let (from, to) = (row_of[later], row_of[earlier]);
                for row in &mut row_of {
                    if *row == from {
                        *row = to;
                    }
                }
            }
        }
    }
    // Rows are ordered by how far down they are at the middle of the
    // receipt, so that a tilt does not put a short row out of place.
    let middle = placed.iter().map(|piece| piece.x).sum::<f32>() / placed.len() as f32;
    let mut rows: Vec<(f32, String)> = Vec::new();
    for row in 0..placed.len() {
        let mut pieces: Vec<&Placed> = placed
            .iter()
            .zip(&row_of)
            .filter(|(_, of)| **of == row)
            .map(|(piece, _)| piece)
            .collect();
        let Some(widest) = pieces
            .iter()
            .max_by(|a, b| a.width.total_cmp(&b.width))
            .map(|widest| widest.level_at(middle))
        else {
            continue;
        };
        pieces.sort_by(|a, b| a.left.total_cmp(&b.left));
        let text: Vec<&str> = pieces.iter().map(|piece| piece.text).collect();
        rows.push((widest, words(&text.join(" "))));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter()
        .map(|(_, text)| text)
        .filter(|text| !text.is_empty())
        .collect()
}

/// What follows a label such as SUBTOTAL at the start of a row, if the row
/// starts with it and an amount follows.
fn printed<'a>(row: &'a str, label: &str) -> Option<&'a str> {
    let row = row.trim_start_matches(['*', ' ']);
    let start = row.get(..label.len())?;
    if !start.eq_ignore_ascii_case(label) {
        return None;
    }
    let rest = row[label.len()..].trim_start_matches([':', ' ', '$']);
    amount(rest).map(|_| rest)
}

/// The first date in a text, printed as 11/07/2026 or as 2026/11/07.
fn date(text: &str) -> Option<NaiveDate> {
    text.as_bytes().windows(10).find_map(|window| {
        let number = |range: std::ops::Range<usize>| -> Option<u32> {
            let digits = &window[range];
            if !digits.iter().all(u8::is_ascii_digit) {
                return None;
            }
            std::str::from_utf8(digits).ok()?.parse().ok()
        };
        let (year, month, day) = if window[2] == b'/' && window[5] == b'/' {
            (number(6..10)?, number(0..2)?, number(3..5)?)
        } else if window[4] == b'/' && window[7] == b'/' {
            (number(0..4)?, number(5..7)?, number(8..10)?)
        } else {
            return None;
        };
        NaiveDate::from_ymd_opt(year as i32, month, day)
    })
}

/// Reads the receipt out of the text found on a photo of it.
pub fn from_text_lines(found: &[TextLine]) -> Result<WarehouseReceipt, Unreadable> {
    let rows = rows(found);
    let subtotal_row = rows
        .iter()
        .position(|row| printed(row, "SUBTOTAL").is_some());
    // "TOTAL NUMBER OF ITEMS SOLD" is not the total: no amount follows it.
    let total_row = rows
        .iter()
        .enumerate()
        .skip(subtotal_row.unwrap_or(0))
        .find(|(_, row)| printed(row, "TOTAL").is_some())
        .map(|(at, _)| at);
    let Some(foot) = subtotal_row.or(total_row) else {
        return Err(Unreadable::NoReceiptOnPhoto);
    };
    let (above, below) = rows.split_at(foot);
    let subtotal = subtotal_row.and_then(|at| printed(&rows[at], "SUBTOTAL"));
    let total = total_row
        .and_then(|at| printed(&rows[at], "TOTAL"))
        .ok_or(Unreadable::Incomplete("total"))?;
    // The receipt of a return prints a minus after every amount.
    let is_return = rows.iter().any(|row| row.contains("REFUND"))
        || subtotal.is_some_and(is_refunded)
        || is_refunded(total);

    let (lines, unapplied_discount_cents) = lines(above, is_return);
    if lines.is_empty() {
        return Err(Unreadable::Incomplete(if is_return {
            "return lines"
        } else {
            "purchase lines"
        }));
    }
    // The warehouse heads the receipt with its number: "SYNTHVILLE #999".
    let warehouse = above.iter().find(|row| {
        row.split_once('#').is_some_and(|(name, number)| {
            !name.trim().is_empty()
                && number
                    .trim_start()
                    .starts_with(|c: char| c.is_ascii_digit())
        })
    });
    let receipt_number = rows
        .iter()
        .map(|row| row.replace(' ', ""))
        .find(|row| is_receipt_number(row));
    let purchased_on = below
        .iter()
        .chain(above)
        .find_map(|row| date(row))
        .ok_or(Unreadable::Incomplete("date"))?;
    Ok(WarehouseReceipt {
        receipt_of: if is_return {
            ReceiptOf::Return
        } else {
            ReceiptOf::Purchase
        },
        receipt_number,
        warehouse: warehouse.cloned().unwrap_or_default(),
        purchased_on,
        lines,
        unapplied_discount_cents,
        subtotal_cents: subtotal.and_then(amount),
        tax_cents: below
            .iter()
            .find_map(|row| printed(row, "TAX"))
            .and_then(amount)
            .unwrap_or(0),
        total_cents: amount(total).ok_or(Unreadable::Incomplete("total"))?,
    })
}
