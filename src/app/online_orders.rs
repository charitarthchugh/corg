use sea_orm::{ActiveValue::Set, DbErr, TransactionTrait, prelude::*, sea_query::OnConflict};
use serde::{Deserialize, Serialize};

use super::{
    Corg, Error,
    locks::lock_purchase,
    purchases::{
        Purchase, PurchaseLineDetails, check_lines, check_order_discount, date_of_purchase,
        invalid, load_purchase, new_line, product_numbered, require_membership,
    },
    returns::returned_quantities,
};
use crate::db::{
    person,
    purchase::{self, Kind},
    purchase_line,
};

/// What a person enters about an Online Order to record it.
#[derive(Deserialize)]
pub struct OnlineOrderDetails {
    pub order_number: String,
    /// The date the order was placed, as `2026-01-15`.
    pub purchased_on: String,
    pub membership_id: i32,
    pub lines: Vec<PurchaseLineDetails>,
    /// A discount on the order as a whole. Its lines share it.
    #[serde(default)]
    pub order_discount_cents: i64,
    pub shipping_cents: i64,
    pub fees_cents: i64,
    pub tax_cents: i64,
    pub total_cents: i64,
}

/// How much of a purchase line's quantity is Ordered, Shipped, Delivered and
/// Cancelled. The four add up to the quantity, so a split shipment is a line
/// with its quantity at more than one stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub ordered: i32,
    pub shipped: i32,
    pub delivered: i32,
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
}

impl Corg {
    /// Records an Online Order that `added_by` entered by hand. Every
    /// purchase line starts as Ordered.
    pub async fn record_online_order(
        &self,
        added_by: &person::Model,
        mut details: OnlineOrderDetails,
    ) -> Result<Purchase, Error> {
        let order_number = details.order_number.trim().to_owned();
        if order_number.is_empty() {
            return invalid("Enter the order number.");
        }
        let purchased_on = date_of_purchase(&details.purchased_on)?;
        check_lines(&mut details.lines)?;
        check_order_discount(details.order_discount_cents, &details.lines)?;
        for (amount, cents) in [
            ("shipping", details.shipping_cents),
            ("fees", details.fees_cents),
            ("tax", details.tax_cents),
            ("total", details.total_cents),
        ] {
            if cents < 0 {
                return invalid(format!("The {amount} cannot be less than zero."));
            }
        }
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
        if !added && purchase.deleted_at.is_some() {
            return Err(Error::OrderInTrash {
                order_number,
                purchase_id: purchase.id,
            });
        }
        if !added {
            return Err(Error::OrderAlreadyRecorded {
                order_number,
                purchase_id: purchase.id,
            });
        }
        for (position, line) in details.lines.iter().enumerate() {
            if line.id.is_some() {
                return invalid("A new purchase cannot contain an existing purchase line.");
            }
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            let mut new_line = new_line(purchase.id, product.id, position, line);
            new_line.ordered_quantity = Set(line.quantity);
            new_line.insert(&transaction).await?;
        }
        let purchase = load_purchase(&transaction, purchase.id).await?;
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
                "Ordered, Shipped, Delivered and Cancelled must add up to the line's quantity of {}.",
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
        line.ordered_quantity = Set(progress.ordered);
        line.shipped_quantity = Set(progress.shipped);
        line.delivered_quantity = Set(progress.delivered);
        line.cancelled_quantity = Set(progress.cancelled);
        line.update(&transaction).await?;
        let purchase = load_purchase(&transaction, purchase_id).await?;
        transaction.commit().await?;
        Ok(purchase)
    }
}
