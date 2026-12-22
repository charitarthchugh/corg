use std::collections::{HashMap, HashSet};

use chrono::{Datelike, NaiveDate};
use sea_orm::prelude::*;
use serde::Serialize;

use super::{
    Corg, Error,
    purchases::{PurchaseSummary, paid_for_lines},
    returns::ReturnSummary,
};
use crate::db::{
    membership, price_adjustment,
    purchase::{self, Kind},
    purchase_line, returns,
};

/// What the household sees first: what is waiting for a person, what was
/// spent, and what is Kept. It is worked out each time, never stored.
#[derive(Default, Serialize)]
pub struct Dashboard {
    /// Empty until the Owner chooses one.
    pub household_name: String,
    pub memberships: u64,
    /// How many purchases are recorded, counting those that Need Review.
    pub purchases: u64,
    /// How many returns are recorded, counting those that Need Review.
    pub returns: u64,
    pub can_read_photos: bool,
    pub needs_review: NeedingReview,
    pub unmatched_return_lines: u64,
    pub online_order_lines: OnTheWay,
    /// The Price Paid of what was purchased.
    pub price_paid: Period,
    /// The refund totals of the returns.
    pub refunds: Period,
    pub price_adjustments: Period,
    pub kept: KeptCounts,
    /// The newest purchases, newest first.
    pub recent_purchases: Vec<PurchaseSummary>,
    /// The newest returns, newest first.
    pub recent_returns: Vec<ReturnSummary>,
}

/// How many imported purchases and returns wait for a person to check them.
#[derive(Default, Serialize)]
pub struct NeedingReview {
    pub purchases: u64,
    pub returns: u64,
}

/// How many lines of Online Orders have some of their quantity at each
/// stage before Delivered. A split line can count at both.
#[derive(Default, Serialize)]
pub struct OnTheWay {
    pub ordered: u64,
    pub shipped: u64,
}

/// An amount in the current month and in the current year, by the date of
/// the purchase, return or Price Adjustment.
#[derive(Default, Serialize)]
pub struct Period {
    pub this_month_cents: i64,
    pub this_year_cents: i64,
}

/// How many of the newest purchases and of the newest returns it lists.
const RECENT: usize = 5;

impl Period {
    /// Adds an amount dated `on` if that is in the month or year of `today`.
    fn add(&mut self, on: NaiveDate, today: NaiveDate, cents: i64) {
        if on.year() != today.year() {
            return;
        }
        self.this_year_cents = self.this_year_cents.saturating_add(cents);
        if on.month() == today.month() {
            self.this_month_cents = self.this_month_cents.saturating_add(cents);
        }
    }
}

#[derive(Default, Serialize)]
pub struct KeptCounts {
    /// How many products have something Kept.
    pub products: u64,
    /// The sum of what is Kept of them.
    pub quantity: i64,
}

fn count<T>(records: &[T], counts: impl Fn(&T) -> bool) -> u64 {
    records.iter().filter(|record| counts(record)).count() as u64
}

impl Corg {
    pub async fn dashboard(&self) -> Result<Dashboard, Error> {
        // Nothing in Trash is on the dashboard.
        let purchases = purchase::Entity::find()
            .filter(purchase::Column::DeletedAt.is_null())
            .all(&self.db)
            .await?;
        let returns = returns::Entity::find()
            .filter(returns::Column::DeletedAt.is_null())
            .all(&self.db)
            .await?;
        let lines = purchase_line::Entity::find().all(&self.db).await?;
        // What a person has not checked yet does not count.
        let counted: HashMap<i32, &purchase::Model> = purchases
            .iter()
            .filter(|purchase| !purchase.needs_review)
            .map(|purchase| (purchase.id, purchase))
            .collect();

        let mut online_order_lines = OnTheWay::default();
        for line in &lines {
            let online = counted
                .get(&line.purchase_id)
                .is_some_and(|purchase| purchase.kind == Kind::Online);
            if online {
                online_order_lines.ordered += u64::from(line.ordered_quantity > 0);
                online_order_lines.shipped += u64::from(line.shipped_quantity > 0);
            }
        }

        let today = self.clock.now().date_naive();
        let mut lines_of: HashMap<i32, Vec<purchase_line::Model>> = HashMap::new();
        for line in lines {
            lines_of.entry(line.purchase_id).or_default().push(line);
        }
        let mut price_paid = Period::default();
        let mut counted_lines: HashSet<i32> = HashSet::new();
        for (purchase_id, lines) in &mut lines_of {
            let Some(purchase) = counted.get(purchase_id) else {
                continue;
            };
            // The order-wide discount is shared between the lines in their order.
            lines.sort_by_key(|line| (line.position, line.id));
            for paid in paid_for_lines(purchase, lines) {
                price_paid.add(purchase.purchased_on, today, paid.price_paid_cents);
            }
            counted_lines.extend(lines.iter().map(|line| line.id));
        }
        let mut refunds = Period::default();
        for a_return in returns.iter().filter(|a_return| !a_return.needs_review) {
            refunds.add(a_return.returned_on, today, a_return.refund_total_cents);
        }
        let mut price_adjustments = Period::default();
        for adjustment in price_adjustment::Entity::find().all(&self.db).await? {
            // A Price Adjustment counts only while its purchase does.
            if counted_lines.contains(&adjustment.purchase_line_id) {
                price_adjustments.add(adjustment.adjusted_on, today, adjustment.amount_cents);
            }
        }

        let kept = self.kept().await?;
        let mut recent_purchases = self.purchases().await?;
        recent_purchases.truncate(RECENT);
        let mut recent_returns = self.returns().await?;
        recent_returns.truncate(RECENT);

        Ok(Dashboard {
            household_name: self.household_name().await?,
            memberships: membership::Entity::find().count(&self.db).await?,
            purchases: purchases.len() as u64,
            returns: returns.len() as u64,
            needs_review: NeedingReview {
                purchases: count(&purchases, |purchase| purchase.needs_review),
                returns: count(&returns, |a_return| a_return.needs_review),
            },
            unmatched_return_lines: self.unmatched_return_lines().await?.len() as u64,
            online_order_lines,
            price_paid,
            refunds,
            price_adjustments,
            kept: KeptCounts {
                products: kept.len() as u64,
                quantity: kept.iter().map(|product| product.kept_quantity).sum(),
            },
            can_read_photos: self.can_read_photos(),
            recent_purchases,
            recent_returns,
        })
    }
}
