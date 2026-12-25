use chrono::NaiveDate;
use sea_orm::{
    ActiveValue::Set, DbErr, SqlErr, TransactionTrait, prelude::*, sea_query::OnConflict,
};
use serde::{Deserialize, Serialize};

use super::{
    Corg, Error,
    locks::lock_purchase,
    price_adjustments,
    purchases::{
        Purchase, PurchaseLineDetails, check_lines, check_order_discount, correct_lines,
        date_of_purchase, invalid, load_purchase, new_line, product_numbered, require_membership,
    },
    returns::returned_quantities,
};
use crate::db::{
    person,
    purchase::{self, Kind},
    purchase_line,
};

/// What a person enters about an Online Order, to record or correct it.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct OnlineOrderDetails {
    /// The order number that costco.com gave the order.
    pub order_number: String,
    /// The date the order was placed, as `2026-01-15`.
    pub purchased_on: String,
    /// The membership the order was placed on.
    pub membership_id: i32,
    /// The purchase lines, at least one.
    pub lines: Vec<PurchaseLineDetails>,
    /// A discount on the order as a whole, in cents. Its lines share it.
    #[serde(default)]
    pub order_discount_cents: i64,
    /// What shipping came to, in cents.
    pub shipping_cents: i64,
    /// What the fees came to, in cents.
    pub fees_cents: i64,
    /// The tax on the order, in cents.
    pub tax_cents: i64,
    /// The total of the order, in cents.
    pub total_cents: i64,
}

/// How much of a purchase line's quantity is Ordered, Shipped, Delivered and
/// Cancelled. The four add up to the quantity, so a split shipment is a line
/// with its quantity at more than one stage.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(default)]
pub struct Progress {
    /// How many are Ordered: placed on costco.com but not yet shipped.
    pub ordered: i32,
    /// How many are Shipped: on their way to the household.
    pub shipped: i32,
    /// How many are Delivered: received by the household, and so Kept.
    pub delivered: i32,
    /// How many are Cancelled: called off before delivery.
    pub cancelled: i32,
}

impl Progress {
    pub(super) fn of(line: &purchase_line::Model) -> Self {
        Self {
            ordered: line.ordered_quantity,
            shipped: line.shipped_quantity,
            delivered: line.delivered_quantity,
            cancelled: line.cancelled_quantity,
        }
    }

    /// A line's whole quantity as Ordered, which is how a line starts.
    pub(super) fn ordered(quantity: i32) -> Self {
        Self {
            ordered: quantity,
            ..Self::default()
        }
    }

    /// Makes this the progress of a purchase line that is being saved.
    pub(super) fn set_on(self, line: &mut purchase_line::ActiveModel) {
        line.ordered_quantity = Set(self.ordered);
        line.shipped_quantity = Set(self.shipped);
        line.delivered_quantity = Set(self.delivered);
        line.cancelled_quantity = Set(self.cancelled);
    }

    /// The progress of a line whose quantity is corrected from `was` to
    /// `quantity`, so that the four still add up to it.
    ///
    /// A line that is wholly at one stage stays wholly at it. Of a split
    /// line, what is added is Ordered, and what is taken away comes off
    /// what is Ordered first, then Shipped, then Cancelled, and off what is
    /// Delivered last.
    pub(super) fn with_quantity(mut self, was: i32, quantity: i32) -> Self {
        let mut stages = [
            &mut self.ordered,
            &mut self.shipped,
            &mut self.cancelled,
            &mut self.delivered,
        ];
        if let Some(whole) = stages.iter_mut().find(|stage| ***stage == was) {
            **whole = quantity;
            return self;
        }
        let mut change = quantity - was;
        if change > 0 {
            *stages[0] += change;
            return self;
        }
        for stage in stages {
            let taken = (-change).min(*stage);
            *stage -= taken;
            change += taken;
        }
        self
    }
}

impl OnlineOrderDetails {
    /// Tidies what was entered and refuses what cannot be an Online Order.
    fn checked(mut self) -> Result<(NaiveDate, Self), Error> {
        self.order_number = self.order_number.trim().to_owned();
        if self.order_number.is_empty() {
            return invalid("Enter the order number.");
        }
        let purchased_on = date_of_purchase(&self.purchased_on)?;
        check_lines(&mut self.lines)?;
        check_order_discount(self.order_discount_cents, &self.lines)?;
        for (amount, cents) in [
            ("shipping", self.shipping_cents),
            ("fees", self.fees_cents),
            ("tax", self.tax_cents),
            ("total", self.total_cents),
        ] {
            if cents < 0 {
                return invalid(format!("The {amount} cannot be less than zero."));
            }
        }
        Ok((purchased_on, self))
    }
}

impl Corg {
    /// Records an Online Order that `added_by` entered by hand. Every
    /// purchase line starts as Ordered.
    pub async fn record_online_order(
        &self,
        added_by: &person::Model,
        details: OnlineOrderDetails,
    ) -> Result<Purchase, Error> {
        let (purchased_on, details) = details.checked()?;
        let order_number = details.order_number.clone();
        // The number of an order that was permanently removed is free again.
        self.remove_expired_from_trash().await?;
        let transaction = self.db.begin().await?;
        require_membership(&transaction, details.membership_id).await?;
        let purchase = purchase::ActiveModel {
            kind: Set(Kind::Online),
            purchased_on: Set(purchased_on),
            warehouse: Set(String::new()),
            order_number: Set(Some(order_number.clone())),
            membership_id: Set(details.membership_id),
            order_discount_cents: Set(details.order_discount_cents),
            shipping_cents: Set(details.shipping_cents),
            fees_cents: Set(details.fees_cents),
            tax_cents: Set(details.tax_cents),
            total_cents: Set(details.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            ..Default::default()
        };
        // Someone else may record the same order at this moment. Theirs then
        // stays the only one.
        let added = purchase::Entity::insert(purchase)
            .on_conflict(
                OnConflict::column(purchase::Column::OrderNumber)
                    .do_nothing()
                    .to_owned(),
            )
            .exec_without_returning(&transaction)
            .await;
        let added = match added {
            Ok(rows) => rows > 0,
            Err(DbErr::RecordNotInserted) => false,
            Err(error) => return Err(error.into()),
        };
        let purchase = purchase::Entity::find()
            .filter(purchase::Column::OrderNumber.eq(order_number.as_str()))
            .one(&transaction)
            .await?
            .ok_or_else(|| DbErr::RecordNotFound(format!("order {order_number}")))?;
        if !added {
            return Err(order_number_taken(order_number, &purchase));
        }
        for (position, line) in details.lines.iter().enumerate() {
            if line.id.is_some() {
                return invalid("A new purchase cannot contain an existing purchase line.");
            }
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            let mut new_line = new_line(purchase.id, product.id, position, line);
            Progress::ordered(line.quantity).set_on(&mut new_line);
            new_line.insert(&transaction).await?;
        }
        let purchase = load_purchase(&transaction, purchase.id).await?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// Replaces what is recorded about an Online Order, also one that Needs
    /// Review. Lines given with their id stay the same purchase lines and
    /// keep their progress, lines without one are added as Ordered, and
    /// lines left out are removed.
    pub async fn correct_online_order(
        &self,
        id: i32,
        details: OnlineOrderDetails,
    ) -> Result<Purchase, Error> {
        let (purchased_on, details) = details.checked()?;
        // The number of an order that was permanently removed is free again.
        self.remove_expired_from_trash().await?;
        let transaction = self.db.begin().await?;
        // Nobody matches a return line to this purchase while it is corrected.
        if !lock_purchase(&transaction, id).await? {
            return Err(Error::NotFound("purchase"));
        }
        let purchase = purchase::Entity::find_by_id(id)
            .filter(purchase::Column::DeletedAt.is_null())
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        if purchase.kind != Kind::Online {
            return invalid(
                "This correction is only for an Online Order. Correct a Warehouse Purchase as a Warehouse Purchase, with its warehouse.",
            );
        }
        // An order number belongs to one Online Order.
        let with_number = purchase::Entity::find()
            .filter(purchase::Column::OrderNumber.eq(details.order_number.as_str()))
            .filter(purchase::Column::Id.ne(id))
            .one(&transaction)
            .await?;
        if let Some(other) = with_number {
            return Err(order_number_taken(details.order_number, &other));
        }
        require_membership(&transaction, details.membership_id).await?;
        let mut purchase: purchase::ActiveModel = purchase.into();
        purchase.order_number = Set(Some(details.order_number.clone()));
        purchase.purchased_on = Set(purchased_on);
        purchase.membership_id = Set(details.membership_id);
        purchase.order_discount_cents = Set(details.order_discount_cents);
        purchase.shipping_cents = Set(details.shipping_cents);
        purchase.fees_cents = Set(details.fees_cents);
        purchase.tax_cents = Set(details.tax_cents);
        purchase.total_cents = Set(details.total_cents);
        if let Err(error) = purchase.update(&transaction).await {
            // Someone else may have taken the order number at this moment.
            let taken = matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_)));
            drop(transaction);
            let other = purchase::Entity::find()
                .filter(purchase::Column::OrderNumber.eq(details.order_number.as_str()))
                .one(&self.db)
                .await?;
            return Err(match other {
                Some(other) if taken => order_number_taken(details.order_number, &other),
                _ => error.into(),
            });
        }
        correct_lines(&transaction, id, Kind::Online, &details.lines).await?;
        let purchase = load_purchase(&transaction, id).await?;
        // A corrected price or discount can leave less paid for a line than
        // its Price Adjustments gave back.
        price_adjustments::check_within_price_paid(&purchase)?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// Sets how much of a purchase line's quantity is at each stage. Any
    /// progress can replace any other, so a mistake can be corrected.
    pub async fn change_progress(
        &self,
        purchase_id: i32,
        line_id: i32,
        progress: Progress,
    ) -> Result<Purchase, Error> {
        let transaction = self.db.begin().await?;
        // Nobody matches a return line to this purchase while it changes.
        if !lock_purchase(&transaction, purchase_id).await? {
            return Err(Error::NotFound("purchase"));
        }
        let purchase = purchase::Entity::find_by_id(purchase_id)
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        let line = purchase_line::Entity::find_by_id(line_id)
            .filter(purchase_line::Column::PurchaseId.eq(purchase_id))
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("purchase line"))?;
        if purchase.kind != Kind::Online {
            return invalid("Only the purchase lines of an Online Order have progress.");
        }
        let stages = [
            progress.ordered,
            progress.shipped,
            progress.delivered,
            progress.cancelled,
        ];
        if stages.iter().any(|quantity| *quantity < 0) {
            return invalid("A quantity cannot be less than zero.");
        }
        let accounted_for: i64 = stages.iter().map(|quantity| i64::from(*quantity)).sum();
        if accounted_for != i64::from(line.quantity) {
            return invalid(format!(
                "The sum of Ordered, Shipped, Delivered and Cancelled must be the line's quantity of {}.",
                line.quantity
            ));
        }
        // What is on confirmed return lines was Delivered: Kept is never negative.
        let returned = returned_quantities(&transaction).await?;
        let returned = returned.get(&line.id).copied().unwrap_or(0);
        if i64::from(progress.delivered) < returned {
            return invalid(format!(
                "{returned} of this purchase line are on confirmed return lines, so at least {returned} must be Delivered. Undo the matches first."
            ));
        }
        let mut line: purchase_line::ActiveModel = line.into();
        progress.set_on(&mut line);
        line.update(&transaction).await?;
        let purchase = load_purchase(&transaction, purchase_id).await?;
        // What is Cancelled is not charged, which can leave less paid for
        // the line than its Price Adjustments gave back.
        price_adjustments::check_within_price_paid(&purchase)?;
        transaction.commit().await?;
        Ok(purchase)
    }
}

/// Why an order number cannot be used: another purchase has it, which may
/// be in Trash.
fn order_number_taken(order_number: String, has_it: &purchase::Model) -> Error {
    match has_it.deleted_at {
        Some(_) => Error::OrderInTrash {
            order_number,
            purchase_id: has_it.id,
        },
        None => Error::OrderAlreadyRecorded {
            order_number,
            purchase_id: has_it.id,
        },
    }
}
