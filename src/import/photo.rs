//! A warehouse receipt as the photo reader finds it on a photo of the
//! paper.
//!
//! The reader gives pieces of text with their positions: an item number and
//! name is one piece and its price another, and their order says little.
//! The pieces are put back into the rows printed on the receipt by where
//! they are, and the rows are then read like those of any other receipt.

use chrono::NaiveDate;

use super::{
    ReceiptLine, ReceiptOf, Unreadable, WarehouseReceipt,
    warehouse_receipt::{amount, is_number, is_receipt_number, is_refunded, lines, words},
};
use crate::{photo_reader::TextLine, warehouses};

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

/// Whether a row starts with a label, in capitals or not.
fn starts_with(row: &str, label: &str) -> bool {
    row.get(..label.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(label))
}

/// The cents of the amount that ends a row: "Regular $ 27.27". The reader
/// often finds a space after the dollar sign.
fn dollars(row: &str) -> Option<i64> {
    let after_sign = row.rsplit_once('$').map(|(_, amount)| amount);
    let last = after_sign.or_else(|| row.rsplit(' ').next())?;
    amount(&last.replace(' ', ""))
}

/// The first date in a text that is printed with two digits for the year,
/// as 11/07/26.
fn short_date(text: &str) -> Option<NaiveDate> {
    text.as_bytes().windows(8).find_map(|window| {
        if window[2] != b'/' || window[5] != b'/' {
            return None;
        }
        let number = |range: std::ops::Range<usize>| -> Option<u32> {
            let digits = std::str::from_utf8(&window[range]).ok()?;
            is_number(digits).then(|| digits.parse().ok())?
        };
        NaiveDate::from_ymd_opt(2000 + number(6..8)? as i32, number(0..2)?, number(3..5)?)
    })
}

/// The warehouse that heads the receipt of a fuel station: "Costco #739".
/// The reader often takes the number sign for "11" or for a letter, and no
/// warehouse number has more than four digits. The warehouse gets the name
/// that Corg offers for it, if Corg knows the number.
fn fuel_warehouse(rows: &[String]) -> Option<String> {
    let after_name = rows
        .iter()
        .find(|row| starts_with(row, "Costco "))?
        .get("Costco ".len()..)?
        .replace(' ', "");
    let digits = match after_name.strip_prefix('#') {
        Some(digits) => digits,
        None if after_name.len() > 4 && after_name.starts_with("11") => &after_name[2..],
        None => after_name.trim_start_matches(|c: char| c.is_ascii_alphabetic()),
    };
    let number: u32 = is_number(digits).then(|| digits.parse().ok())??;
    let known = warehouses::all()
        .iter()
        .find(|warehouse| warehouse.number == number);
    Some(match known {
        Some(warehouse) => warehouse.label.clone(),
        None => format!("Costco #{number}"),
    })
}

/// Reads the receipt of a fuel station, if the rows are those of one. It
/// has no item numbers and no subtotal. It prints the pump, the gallons and
/// the price of a gallon, then the grade of fuel with its amount, then
/// "Total Sale". The fuel is one purchase line that is a service. Corg does
/// not record the gallons.
fn fuel(rows: &[String]) -> Option<Result<WarehouseReceipt, Unreadable>> {
    let total_row = rows.iter().position(|row| starts_with(row, "Total Sale"))?;
    let has = |row: &str, word: &str| row.to_ascii_lowercase().contains(word);
    rows.iter().find(|row| has(row, "gallons"))?;
    Some((|| {
        let total_cents = dollars(&rows[total_row]).ok_or(Unreadable::Incomplete("total"))?;
        // The grade is on the row under "Product Amount".
        let headed = rows[..total_row]
            .iter()
            .position(|row| has(row, "product") && has(row, "amount"))
            .and_then(|head| rows[..total_row].get(head + 1));
        let line = headed.and_then(|row| {
            let price_cents = dollars(row)?;
            let (grade, _) = row.split_once('$').or_else(|| row.rsplit_once(' '))?;
            let grade = grade.trim();
            (!grade.is_empty()).then(|| ReceiptLine {
                item_number: format!("FUEL-{}", grade.to_uppercase().replace(' ', "-")),
                name: format!("{grade} Fuel"),
                quantity: 1,
                price_cents,
                discount_cents: 0,
                is_service: true,
            })
        });
        let line = line.ok_or(Unreadable::Incomplete("fuel line"))?;
        let dated = rows
            .iter()
            .find_map(|row| date(row).or_else(|| short_date(row)))
            .ok_or(Unreadable::Incomplete("date"))?;
        // An invoice number is short, and other days and other stations use
        // it too.
        let invoice = rows
            .iter()
            .filter(|row| starts_with(row, "Invoice"))
            .find_map(|row| row.rsplit(' ').next().filter(|last| is_number(last)));
        Ok(WarehouseReceipt {
            receipt_of: ReceiptOf::Purchase,
            receipt_number: invoice.map(|invoice| format!("fuel-{dated}-{invoice}")),
            warehouse: fuel_warehouse(rows).unwrap_or_default(),
            dated,
            lines: vec![line],
            unapplied_discount_cents: 0,
            subtotal_cents: None,
            tax_cents: 0,
            total_cents,
        })
    })())
}

/// Reads the receipt out of the text found on a photo of it.
pub fn from_text_lines(found: &[TextLine]) -> Result<WarehouseReceipt, Unreadable> {
    let rows = rows(found);
    if let Some(fuel) = fuel(&rows) {
        return fuel;
    }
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
    let dated = below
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
        dated,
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
