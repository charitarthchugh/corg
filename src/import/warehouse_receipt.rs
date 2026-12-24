//! The receipt of a Warehouse Purchase, as costco.com shows it under
//! "View Receipt" and as that prints to a PDF.
//!
//! Both layouts are first turned into the rows printed on the receipt, and
//! the rows are then read the same way. A row printed in a PDF can be
//! glued to the next ("2 @ 6.99E 9000103 KS ALMOND MLK 13.98 N"), so rows
//! are read by their pattern.

use chrono::NaiveDate;
use scraper::{Html, Selector};

use super::{ReceiptLine, ReceiptOf, Unreadable, WarehouseReceipt};
use crate::money;

/// What a receipt prints, whatever it was read from.
struct Printed {
    warehouse: Option<String>,
    receipt_number: Option<String>,
    /// Every row of the receipt, in the order printed.
    rows: Vec<String>,
}

/// Reads the receipt that is open on a saved "Orders and Purchases" page.
pub fn from_page(page: &str) -> Result<WarehouseReceipt, Unreadable> {
    let page = Html::parse_document(page);
    let select = |selector| Selector::parse(selector).expect("a valid selector");
    let receipt = page
        .select(&select("#dataToPrint"))
        .next()
        .ok_or(Unreadable::NotAReceipt)?;
    let table = receipt
        .select(&select("table"))
        .next()
        .ok_or(Unreadable::NotAReceipt)?;

    // Above the table come the warehouse, its address and the barcode.
    let above: Vec<&str> = receipt
        .descendants()
        .take_while(|node| node.id() != table.id())
        .filter_map(|node| node.value().as_text())
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .collect();
    let cells = select("td, th");
    let rows = table
        .select(&select("tr"))
        .map(|row| {
            let cells: Vec<String> = row
                .select(&cells)
                .map(|cell| words(&cell.text().collect::<String>()))
                .filter(|cell| !cell.is_empty())
                .collect();
            cells.join(" ")
        })
        .filter(|row| !row.is_empty())
        .collect();
    Printed {
        warehouse: above
            .iter()
            .find(|text| !is_receipt_number(text))
            .map(|text| words(text)),
        receipt_number: above
            .iter()
            .find(|text| is_receipt_number(text))
            .map(|text| (*text).to_owned()),
        rows,
    }
    .read()
}

/// Reads the receipt out of the text of a PDF printed from that page.
pub fn from_pdf_text(text: &str) -> Result<WarehouseReceipt, Unreadable> {
    let rows: Vec<String> = text
        .lines()
        .map(words)
        .filter(|row| !row.is_empty())
        .collect();
    let receipt_number = rows
        .iter()
        .flat_map(|row| row.split(' '))
        .find(|word| is_receipt_number(word))
        .map(str::to_owned);
    // The warehouse heads the receipt as "SYNTHVILLE #999", but its address
    // is glued to it. Its number is printed again at the foot, as "Whse: 999".
    let number = text.split_once("Whse:").map(|(_, rest)| {
        let digits = rest.trim_start().chars().take_while(char::is_ascii_digit);
        digits.collect::<String>()
    });
    let warehouse = rows
        .iter()
        .find_map(|row| row.split_once('#'))
        .map(|(name, _)| match &number {
            Some(number) if !number.is_empty() => format!("{} #{number}", name.trim()),
            _ => name.trim().to_owned(),
        })
        .filter(|warehouse| !warehouse.is_empty());
    Printed {
        warehouse,
        receipt_number,
        rows,
    }
    .read()
}

/// A row between the head of the receipt and its subtotal.
enum Row {
    Line {
        item_number: String,
        name: String,
        price_cents: i64,
    },
    /// Money off the line for the item it names: "374872 / 5331 4.00-".
    Discount { item_number: String, cents: i64 },
}

impl Printed {
    fn read(self) -> Result<WarehouseReceipt, Unreadable> {
        let Some(subtotal_row) = self.rows.iter().position(|row| row.starts_with("SUBTOTAL"))
        else {
            return Err(Unreadable::NotAReceipt);
        };
        let (above, below) = self.rows.split_at(subtotal_row);
        let printed = |label: &str| {
            below.iter().find_map(|row| {
                let row = row.trim_start_matches('*').trim_start();
                Some(row.strip_prefix(label)?.trim_start())
            })
        };
        let subtotal = printed("SUBTOTAL").ok_or(Unreadable::NotAReceipt)?;
        let total = printed("Total").ok_or(Unreadable::Incomplete("total"))?;
        // The receipt of a return prints a minus after every amount.
        let is_return = self.rows.iter().any(|row| row.contains("REFUND"))
            || is_refunded(subtotal)
            || is_refunded(total);

        let (lines, unapplied_discount_cents) = lines(above, is_return);
        if lines.is_empty() {
            return Err(Unreadable::Incomplete(if is_return {
                "return lines"
            } else {
                "purchase lines"
            }));
        }
        let tax_cents = match printed("TAX") {
            Some(tax) => amount(tax).ok_or(Unreadable::Incomplete("tax"))?,
            None => 0,
        };
        Ok(WarehouseReceipt {
            receipt_of: if is_return {
                ReceiptOf::Return
            } else {
                ReceiptOf::Purchase
            },
            receipt_number: Some(
                self.receipt_number
                    .ok_or(Unreadable::Incomplete("receipt number"))?,
            ),
            warehouse: self.warehouse.ok_or(Unreadable::Incomplete("warehouse"))?,
            dated: below
                .iter()
                .find_map(|row| date(row))
                .ok_or(Unreadable::Incomplete("date"))?,
            lines,
            unapplied_discount_cents,
            subtotal_cents: amount(subtotal),
            tax_cents,
            total_cents: amount(total).ok_or(Unreadable::Incomplete("total"))?,
        })
    }
}

/// The lines printed on the rows above a receipt's subtotal, each with the
/// discounts that name its item, and the discounts that name no line.
pub(super) fn lines(above: &[String], is_return: bool) -> (Vec<ReceiptLine>, i64) {
    let mut lines: Vec<ReceiptLine> = Vec::new();
    let mut unapplied_discount_cents = 0;
    // "2 @ 6.99" comes before the line it is the quantity of.
    let mut quantity = None;
    for row in above {
        let row = match bought_several(row) {
            Some((several, rest)) => {
                quantity = Some(several);
                rest
            }
            None => row,
        };
        // On a return, what is given back has the minus and a discount
        // taken back does not: the other way round from a purchase.
        let turned;
        let row = if is_return {
            turned = with_amount_turned(row);
            &turned
        } else {
            row
        };
        match Row::read(row) {
            Some(Row::Line {
                item_number,
                name,
                price_cents,
            }) => lines.push(ReceiptLine {
                item_number,
                name,
                quantity: quantity.take().unwrap_or(1),
                price_cents,
                discount_cents: 0,
                is_service: false,
            }),
            Some(Row::Discount { item_number, cents }) => {
                let named = lines
                    .iter_mut()
                    .rev()
                    .find(|line| line.item_number == item_number);
                match named {
                    Some(line) => line.discount_cents += cents,
                    None => unapplied_discount_cents += cents,
                }
            }
            None => {}
        }
    }
    (lines, unapplied_discount_cents)
}

impl Row {
    /// Reads "E 9000101 KS ORG EGGS 9.49 N" or "374872 / 5331 4.00-". A
    /// paper receipt prints that discount as "2030193 TPD/1944033 5.00-".
    fn read(row: &str) -> Option<Self> {
        let mut words: Vec<&str> = row.split(' ').collect();
        // Some lines start with a letter, such as E on food.
        let flag = words.first()?;
        if flag.len() <= 2 && flag.chars().all(|c| c.is_ascii_alphabetic()) {
            words.remove(0);
        }
        // Most end with a letter that says whether they are taxed.
        if let [.., price, taxed] = words[..]
            && taxed.len() == 1
            && taxed.chars().all(|c| c.is_ascii_alphabetic())
            && price.contains('.')
        {
            words.pop();
        }
        let [item_number, name @ .., price] = &words[..] else {
            return None;
        };
        if !is_number(item_number) || name.is_empty() || !price.contains('.') {
            return None;
        }
        match price.strip_suffix('-') {
            Some(discount) => {
                let named = name.concat();
                let (_, named) = named.rsplit_once('/')?;
                is_number(named).then_some(())?;
                Some(Self::Discount {
                    item_number: named.to_owned(),
                    cents: money::cents(discount)?,
                })
            }
            None => {
                let name = name.join(" ");
                let name = name.trim_matches('*').trim();
                (!name.is_empty()).then_some(())?;
                Some(Self::Line {
                    item_number: (*item_number).to_owned(),
                    name: name.to_owned(),
                    price_cents: money::cents(price)?,
                })
            }
        }
    }
}

/// Splits "2 @ 6.99" off the start of a row: the quantity and what follows
/// the unit price.
fn bought_several(row: &str) -> Option<(i32, &str)> {
    let (quantity, rest) = row.split_once('@')?;
    let quantity = quantity
        .trim()
        .parse()
        .ok()
        .filter(|quantity| *quantity > 0)?;
    let rest = rest.trim_start();
    // The receipt of a return has a minus after the unit price.
    let rest = rest[amount_length(rest)?..].trim_start_matches('-');
    Some((quantity, rest.trim_start()))
}

/// A row with the minus after its amount taken away, or added if it had
/// none: "9000103 KS ALMOND MLK 6.99- N" becomes "9000103 KS ALMOND MLK
/// 6.99 N".
fn with_amount_turned(row: &str) -> String {
    let mut words: Vec<String> = row.split(' ').map(str::to_owned).collect();
    let is_flag = |word: &String| word.len() == 1 && word.chars().all(|c| c.is_ascii_alphabetic());
    let amount = match &words[..] {
        [.., amount, flag] if is_flag(flag) && amount.contains('.') => words.len() - 2,
        _ => words.len() - 1,
    };
    let word = &mut words[amount];
    if word.contains('.') {
        *word = match word.strip_suffix('-') {
            Some(given_back) => given_back.to_owned(),
            None => format!("{word}-"),
        };
    }
    words.join(" ")
}

/// How many bytes at the start of a text are an amount such as "1,234.56".
fn amount_length(text: &str) -> Option<usize> {
    let dot = text.find('.')?;
    let whole = &text.as_bytes()[..dot];
    let cents = text.as_bytes().get(dot + 1..dot + 3)?;
    let is_whole = !whole.is_empty() && whole.iter().all(|b| b.is_ascii_digit() || *b == b',');
    (is_whole && cents.iter().all(u8::is_ascii_digit)).then_some(dot + 3)
}

/// The cents of the amount a text starts with.
pub(super) fn amount(text: &str) -> Option<i64> {
    money::cents(&text[..amount_length(text)?])
}

/// Whether the amount a text starts with has the minus of money given back.
pub(super) fn is_refunded(text: &str) -> bool {
    amount_length(text).is_some_and(|length| text[length..].starts_with('-'))
}

/// The first date in a text, printed as 11/07/2026. Whatever is glued to
/// its front is ignored.
fn date(text: &str) -> Option<NaiveDate> {
    text.as_bytes().windows(10).find_map(|window| {
        if window[2] != b'/' || window[5] != b'/' {
            return None;
        }
        let number = |range: std::ops::Range<usize>| -> Option<u32> {
            let digits = std::str::from_utf8(&window[range]).ok()?;
            is_number(digits).then(|| digits.parse().ok())?
        };
        NaiveDate::from_ymd_opt(number(6..10)? as i32, number(0..2)?, number(3..5)?)
    })
}

pub(super) fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The number under the barcode is far longer than anything else printed.
pub(super) fn is_receipt_number(text: &str) -> bool {
    text.len() >= 15 && is_number(text)
}

/// A text with each run of spaces and line breaks as one space.
pub(super) fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
