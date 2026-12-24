use std::collections::HashMap;

use chrono::NaiveDate;
use sea_orm::{ActiveValue::Set, ConnectionTrait, QueryOrder, TransactionTrait, prelude::*};
use serde::{Deserialize, Serialize};

use super::{
    Corg, Error,
    locks::lock_purchase,
    purchases::{Purchase, invalid, load_purchase},
};
use crate::db::{price_adjustment, purchase_line};
use crate::money;

/// What a person enters about a Price Adjustment, to record or correct it.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct PriceAdjustmentDetails {
    /// The date Costco gave the money back, as `2026-01-29`.
    pub adjusted_on: String,
    /// The money given back on the purchase line, in cents.
    pub amount_cents: i64,
}

/// Money given back on a purchase line whose goods the household keeps. It
/// is not a return: it changes neither the quantity Kept nor Price Paid.
#[derive(Clone, Serialize)]
pub struct PriceAdjustment {
    pub id: i32,
    pub adjusted_on: String,
    pub amount_cents: i64,
}

impl PriceAdjustmentDetails {
    /// Refuses what cannot be a Price Adjustment.
    fn checked(&self) -> Result<NaiveDate, Error> {
        let adjusted_on =
            NaiveDate::parse_from_str(self.adjusted_on.trim(), "%Y-%m-%d").or_else(|_| {
                invalid("Enter the date of the Price Adjustment, for example 2026-01-29.")
            })?;
        if self.amount_cents < 1 {
            return invalid("Enter a Price Adjustment of more than zero.");
        }
        Ok(adjusted_on)
    }
}

/// The Price Adjustments on these purchase lines, each line's oldest first.
pub(super) async fn of_lines(
    db: &impl ConnectionTrait,
    line_ids: impl IntoIterator<Item = i32>,
) -> Result<HashMap<i32, Vec<PriceAdjustment>>, Error> {
    let adjustments = price_adjustment::Entity::find()
        .filter(price_adjustment::Column::PurchaseLineId.is_in(line_ids))
        .order_by_asc(price_adjustment::Column::AdjustedOn)
        .order_by_asc(price_adjustment::Column::Id)
        .all(db)
        .await?;
    let mut of_lines: HashMap<i32, Vec<PriceAdjustment>> = HashMap::new();
    for adjustment in adjustments {
        of_lines
            .entry(adjustment.purchase_line_id)
            .or_default()
            .push(PriceAdjustment {
                id: adjustment.id,
                adjusted_on: adjustment.adjusted_on.to_string(),
                amount_cents: adjustment.amount_cents,
            });
    }
    Ok(of_lines)
}

/// Removes the Price Adjustments of purchase lines that are being removed.
pub(super) async fn remove_with_lines(
    db: &impl ConnectionTrait,
    line_ids: impl IntoIterator<Item = i32>,
) -> Result<(), Error> {
    price_adjustment::Entity::delete_many()
        .filter(price_adjustment::Column::PurchaseLineId.is_in(line_ids))
        .exec(db)
        .await?;
    Ok(())
}

/// Refuses a purchase on which Costco would have given back more on a line
/// than the household paid for it.
pub(super) fn check_within_price_paid(purchase: &Purchase) -> Result<(), Error> {
    for line in &purchase.lines {
        if line.price_adjustments_cents > i128::from(line.price_paid_cents) {
            return invalid(format!(
                "The Price Adjustments on the purchase line for item number {} would be ${} in total. That is more than the ${} paid for it.",
                line.product.item_number,
                money::dollars(i64::try_from(line.price_adjustments_cents).unwrap_or(i64::MAX)),
                money::dollars(line.price_paid_cents)
            ));
        }
    }
    Ok(())
}

async fn require_line(
    db: &impl ConnectionTrait,
    purchase_id: i32,
    line_id: i32,
) -> Result<(), Error> {
    purchase_line::Entity::find_by_id(line_id)
        .filter(purchase_line::Column::PurchaseId.eq(purchase_id))
        .one(db)
        .await?
        .ok_or(Error::NotFound("purchase line"))?;
    Ok(())
}

async fn require_adjustment(
    db: &impl ConnectionTrait,
    purchase_id: i32,
    line_id: i32,
    id: i32,
) -> Result<price_adjustment::Model, Error> {
    require_line(db, purchase_id, line_id).await?;
    price_adjustment::Entity::find_by_id(id)
        .filter(price_adjustment::Column::PurchaseLineId.eq(line_id))
        .one(db)
        .await?
        .ok_or(Error::NotFound("Price Adjustment"))
}

impl Corg {
    /// Records money Costco gave back on a purchase line.
    pub async fn record_price_adjustment(
        &self,
        purchase_id: i32,
        line_id: i32,
        details: PriceAdjustmentDetails,
    ) -> Result<Purchase, Error> {
        let transaction = self.db.begin().await?;
        // Of several people adjusting this purchase at once, each sees
        // what the others recorded before the total is checked.
        if !lock_purchase(&transaction, purchase_id).await? {
            return Err(Error::NotFound("purchase line"));
        }
        require_line(&transaction, purchase_id, line_id).await?;
        let adjusted_on = details.checked()?;
        price_adjustment::ActiveModel {
            purchase_line_id: Set(line_id),
            adjusted_on: Set(adjusted_on),
            amount_cents: Set(details.amount_cents),
            ..Default::default()
        }
        .insert(&transaction)
        .await?;
        let purchase = load_purchase(&transaction, purchase_id).await?;
        check_within_price_paid(&purchase)?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// Replaces the date and amount of a Price Adjustment.
    pub async fn correct_price_adjustment(
        &self,
        purchase_id: i32,
        line_id: i32,
        id: i32,
        details: PriceAdjustmentDetails,
    ) -> Result<Purchase, Error> {
        let transaction = self.db.begin().await?;
        // As when one is recorded.
        if !lock_purchase(&transaction, purchase_id).await? {
            return Err(Error::NotFound("purchase line"));
        }
        let adjustment = require_adjustment(&transaction, purchase_id, line_id, id).await?;
        let adjusted_on = details.checked()?;
        let mut adjustment: price_adjustment::ActiveModel = adjustment.into();
        adjustment.adjusted_on = Set(adjusted_on);
        adjustment.amount_cents = Set(details.amount_cents);
        adjustment.update(&transaction).await?;
        let purchase = load_purchase(&transaction, purchase_id).await?;
        check_within_price_paid(&purchase)?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// Removes a Price Adjustment that should not have been recorded.
    pub async fn remove_price_adjustment(
        &self,
        purchase_id: i32,
        line_id: i32,
        id: i32,
    ) -> Result<Purchase, Error> {
        let transaction = self.db.begin().await?;
        let adjustment = require_adjustment(&transaction, purchase_id, line_id, id).await?;
        adjustment.delete(&transaction).await?;
        let purchase = load_purchase(&transaction, purchase_id).await?;
        transaction.commit().await?;
        Ok(purchase)
    }
}
