use std::collections::HashMap;

use sea_orm::prelude::*;
use serde::Serialize;

use super::{
    Corg, Error,
    products::{self, Product},
    purchases::{PurchaseOfLine, warehouse_of},
    returns::returned_quantities,
};
use crate::db::{
    product,
    purchase::{self, Kind},
    purchase_line,
};

/// A product the household has Kept some of.
#[derive(Serialize)]
pub struct KeptProduct {
    pub product: Product,
    /// The sum of what is Kept on its purchase lines.
    pub kept_quantity: i64,
    /// The purchase lines behind that quantity, newest purchase first.
    pub purchase_lines: Vec<KeptPurchaseLine>,
}

/// A purchase line with some of its quantity Kept.
#[derive(Clone, Serialize)]
pub struct KeptPurchaseLine {
    pub id: i32,
    pub purchase: PurchaseOfLine,
    /// What was bought on the line.
    pub quantity: i32,
    pub kept_quantity: i32,
}

/// How much of a purchase line the household has received: all of it in a
/// warehouse, and what is Delivered of an Online Order.
pub(super) fn received_quantity(purchase: &purchase::Model, line: &purchase_line::Model) -> i32 {
    match purchase.kind {
        Kind::Warehouse => line.quantity,
        Kind::Online => line.delivered_quantity,
    }
}

impl Corg {
    /// What the household received and has not returned, by product name.
    /// It is worked out from the purchases each time, never stored.
    pub async fn kept(&self) -> Result<Vec<KeptProduct>, Error> {
        let purchases: HashMap<i32, purchase::Model> = purchase::Entity::find()
            // Nothing in Trash counts as Kept.
            .filter(purchase::Column::DeletedAt.is_null())
            .all(&self.db)
            .await?
            .into_iter()
            .map(|purchase| (purchase.id, purchase))
            .collect();
        let lines = purchase_line::Entity::find().all(&self.db).await?;
        let returned = returned_quantities(&self.db).await?;
        let mut kept: Vec<(&purchase::Model, purchase_line::Model, i32)> = lines
            .into_iter()
            .filter_map(|line| {
                let purchase = purchases.get(&line.purchase_id)?;
                // What a person has not checked yet does not count.
                if purchase.needs_review {
                    return None;
                }
                // What is on confirmed return lines is no longer Kept.
                let returned = returned.get(&line.id).copied().unwrap_or(0);
                let kept_quantity = i64::from(received_quantity(purchase, &line)) - returned;
                let kept_quantity = i32::try_from(kept_quantity).unwrap_or(0);
                (kept_quantity > 0).then_some((purchase, line, kept_quantity))
            })
            .collect();
        kept.sort_by(|(purchase, line, _), (other_purchase, other_line, _)| {
            (other_purchase.purchased_on, other_purchase.id)
                .cmp(&(purchase.purchased_on, purchase.id))
                .then(line.position.cmp(&other_line.position))
        });

        // A service cannot be kept, so its purchase lines have no product here.
        let products = product::Entity::find()
            .filter(product::Column::Id.is_in(kept.iter().map(|(_, line, _)| line.product_id)))
            .filter(product::Column::IsService.eq(false))
            .all(&self.db)
            .await?;
        let mut by_product: HashMap<i32, KeptProduct> = products::described(&self.db, products)
            .await?
            .into_iter()
            .map(|(id, product)| {
                let kept = KeptProduct {
                    product,
                    kept_quantity: 0,
                    purchase_lines: Vec::new(),
                };
                (id, kept)
            })
            .collect();
        for (purchase, line, kept_quantity) in kept {
            let Some(product) = by_product.get_mut(&line.product_id) else {
                continue;
            };
            product.kept_quantity += i64::from(kept_quantity);
            product.purchase_lines.push(KeptPurchaseLine {
                id: line.id,
                purchase: PurchaseOfLine {
                    id: purchase.id,
                    purchased_on: purchase.purchased_on.to_string(),
                    warehouse: warehouse_of(purchase),
                    order_number: purchase.order_number.clone(),
                },
                quantity: line.quantity,
                kept_quantity,
            });
        }
        let mut kept: Vec<KeptProduct> = by_product.into_values().collect();
        kept.sort_by(|one, other| {
            (one.product.name.to_lowercase(), one.product.id)
                .cmp(&(other.product.name.to_lowercase(), other.product.id))
        });
        Ok(kept)
    }
}
