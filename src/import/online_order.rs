//! The details of an Online Order, as costco.com shows them under "Order
//! Details" and as that page prints to a PDF.
//!
//! Both are first turned into the rows of text a person reads down the
//! page, and the rows are then read the same way. Only the delivered
//! shipment follows a real page: how Costco words a shipment that is
//! Ordered, Shipped or Cancelled is a guess.

use chrono::NaiveDate;
use scraper::Html;

use super::{
    OnlineOrder, OrderLine, Stage, Unreadable,
    warehouse_receipt::{is_number, words},
};
use crate::money;

/// Reads the order on a saved "Order Details" page, if the page is one.
pub fn from_page(page: &str) -> Result<Option<OnlineOrder>, Unreadable> {
    let page = Html::parse_document(page);
    let rows: Vec<String> = page
        .root_element()
        .descendants()
        .filter(|node| {
            let parent = node.parent().and_then(|parent| parent.value().as_element());
            !parent.is_some_and(|parent| matches!(parent.name(), "script" | "style"))
        })
        .filter_map(|node| node.value().as_text())
        .map(|text| words(text))
        .filter(|row| !row.is_empty())
        .collect();
    read(&rows)
}

/// Reads the order out of the text of a PDF printed from that page, if it
/// holds one.
pub fn from_pdf_text(text: &str) -> Result<Option<OnlineOrder>, Unreadable> {
    let rows: Vec<String> = text
        .lines()
        .map(words)
        .filter(|row| !row.is_empty())
        .collect();
    read(&rows)
}

/// The amounts of the order summary, as far as they are printed.
#[derive(Default)]
struct Summary {
    subtotal_cents: Option<i64>,
    order_discount_cents: i64,
    shipping_cents: i64,
    fees_cents: i64,
    tax_cents: i64,
    total_cents: Option<i64>,
}

impl Summary {
    /// Records the amount printed under a label, if the label is one of
    /// the summary's.
    fn record(&mut self, label: &str, cents: i64) {
        let label = label.to_lowercase();
        if label.starts_with("subtotal") {
            self.subtotal_cents.get_or_insert(cents);
        } else if label.contains("discount") {
            self.order_discount_cents += cents;
        } else if label.starts_with("shipping") {
            self.shipping_cents += cents;
        } else if label.contains("fee") {
            self.fees_cents += cents;
        } else if label.contains("tax") {
            // A PDF glues the tooltip's name to it: "Taxinfo".
            self.tax_cents += cents;
        } else if label == "total" || label == "order total" {
            self.total_cents.get_or_insert(cents);
        }
    }
}

fn read(rows: &[String]) -> Result<Option<OnlineOrder>, Unreadable> {
    // What follows a label on its row, or the next row if nothing does.
    let labelled = |label: &str| {
        rows.iter().enumerate().find_map(|(at, row)| {
            let rest = row.strip_prefix(label)?.trim();
            match rest.is_empty() {
                true => rows.get(at + 1).map(String::as_str),
                false => Some(rest),
            }
        })
    };
    let first_word = |text: &'_ str| text.split(' ').next().unwrap_or_default().to_owned();
    let Some(order_number) = labelled("Order Number")
        .map(first_word)
        .filter(|number| is_number(number))
    else {
        return Ok(None);
    };
    let start = rows
        .iter()
        .position(|row| row.starts_with("Order Number"))
        .unwrap_or_default();

    let mut summary = Summary::default();
    let mut lines = Vec::new();
    // The stage of the shipment being read.
    let mut stage = None;
    let mut at = start;
    while at < rows.len() {
        let row = &rows[at];
        if let Some(heading) = Stage::of_heading(row) {
            stage = Some(heading);
        } else if let Some(step) = Step::read(row) {
            // Each shipment lists its steps. The last one completed is
            // where the shipment is, whatever its heading says.
            if step.completed {
                stage = Some(step.stage);
            } else if step.first {
                stage = None;
            }
        } else if let Some(line) = line_at(rows, at, stage) {
            lines.push(line);
            at += LINE_ROWS;
            continue;
        } else if lines.is_empty()
            && let Some(cents) = rows.get(at + 1).and_then(|next| dollars(next))
        {
            // The summary comes before the first shipment.
            summary.record(row, cents);
            at += 2;
            continue;
        }
        at += 1;
    }
    if lines.is_empty() {
        // A list of orders names them too, but shows no purchase lines.
        return Ok(None);
    }
    let ordered_on = labelled("Order Date")
        .map(first_word)
        .and_then(|date| NaiveDate::parse_from_str(&date, "%m/%d/%Y").ok())
        .ok_or(Unreadable::IncompleteOrder("order date"))?;
    Ok(Some(OnlineOrder {
        order_number,
        ordered_on,
        lines,
        subtotal_cents: summary.subtotal_cents,
        order_discount_cents: summary.order_discount_cents,
        shipping_cents: summary.shipping_cents,
        fees_cents: summary.fees_cents,
        tax_cents: summary.tax_cents,
        total_cents: summary
            .total_cents
            .ok_or(Unreadable::IncompleteOrder("total"))?,
    }))
}

/// How many rows a purchase line takes from its item number on.
const LINE_ROWS: usize = 5;

/// Reads the purchase line whose item number is on a row. It is printed as
/// its name, "Item 9000301", "$12.49", "Quantity 2", "Total" and "$24.98".
/// The item number alone is printed again further down, for a review.
fn line_at(rows: &[String], at: usize, stage: Option<Stage>) -> Option<OrderLine> {
    let [item, _unit_price, quantity, total, price] = rows.get(at..at + LINE_ROWS)? else {
        return None;
    };
    let item_number = item.strip_prefix("Item ")?.trim(); // glossary-ok: what Costco prints
    let quantity: i32 = quantity.strip_prefix("Quantity ")?.trim().parse().ok()?;
    if !is_number(item_number) || total != "Total" {
        return None;
    }
    Some(OrderLine {
        item_number: item_number.to_owned(),
        name: rows.get(at.checked_sub(1)?)?.clone(),
        quantity,
        price_cents: dollars(price)?,
        stage,
    })
}

/// The cents of an amount printed as "$27.99" or, for a discount, "-$10.00".
fn dollars(text: &str) -> Option<i64> {
    let amount = text.strip_prefix('-').unwrap_or(text);
    amount.starts_with('$').then(|| money::cents(amount))?
}

impl Stage {
    /// The stage a shipment's heading names: "Delivered on 10/07/2026".
    fn of_heading(row: &str) -> Option<Self> {
        [
            ("Order Placed on ", Self::Ordered),
            ("Shipped on ", Self::Shipped),
            ("Delivered on ", Self::Delivered),
            ("Cancelled on ", Self::Cancelled),
            ("Canceled on ", Self::Cancelled),
        ]
        .into_iter()
        .find_map(|(heading, stage)| row.starts_with(heading).then_some(stage))
    }
}

/// One step of a shipment's progress: "2 of 3 Shipped October 06 completed".
/// A PDF numbers the steps as well: "2. 2 of 3 Shipped".
struct Step {
    first: bool,
    stage: Stage,
    completed: bool,
}

impl Step {
    fn read(row: &str) -> Option<Self> {
        let mut words = row.split(' ').peekable();
        if words.peek()?.ends_with('.') {
            words.next();
        }
        let step: u32 = words.next()?.parse().ok()?;
        (words.next()? == "of").then_some(())?;
        words.next()?.parse::<u32>().ok()?;
        let stage = match words.next()? {
            "Order" => Stage::Ordered,
            "Shipped" => Stage::Shipped,
            "Delivered" => Stage::Delivered,
            _ => return None,
        };
        Some(Self {
            first: step == 1,
            stage,
            completed: row.ends_with("completed"),
        })
    }
}
