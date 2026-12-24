use std::collections::HashMap;

use chrono::NaiveDate;
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, DbErr, QueryOrder, TransactionTrait, prelude::*,
    sea_query::OnConflict,
};
use serde::{Deserialize, Serialize};

use super::{
    Corg, Error,
    locks::lock_purchase,
    online_orders::Progress,
    price_adjustments::{self, PriceAdjustment},
    products::{self, Product},
    returns::returned_quantities,
};
use crate::db::{
    membership, person, product,
    purchase::{self, Kind},
    purchase_line,
};
use crate::money;
use crate::warehouses::{self, Warehouse};

/// What a person enters about a Warehouse Purchase, to record or correct it.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct WarehousePurchaseDetails {
    /// The date on the receipt, as `2026-01-15`.
    pub purchased_on: String,
    /// The Costco warehouse the purchase was made at, by its name.
    pub warehouse: String,
    /// The membership the purchase was made on.
    pub membership_id: i32,
    /// The purchase lines, at least one.
    pub lines: Vec<PurchaseLineDetails>,
    /// A discount on the purchase as a whole, in cents. Its lines share it.
    #[serde(default)]
    pub order_discount_cents: i64,
    /// The tax on the receipt, in cents.
    pub tax_cents: i64,
    /// The total printed on the receipt, in cents.
    pub total_cents: i64,
}

/// The quantity of a purchase line or return line whose quantity a person
/// left out: most lines are for one.
pub const QUANTITY_WHEN_LEFT_OUT: i32 = 1;

pub(super) fn quantity_when_left_out() -> i32 {
    QUANTITY_WHEN_LEFT_OUT
}

/// What a person enters about one purchase line.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct PurchaseLineDetails {
    /// The purchase line to correct. Without it, the line is new. A line
    /// of the purchase that is left out of a correction is taken off it.
    #[serde(default)]
    pub id: Option<i32>,
    /// The item number that Costco sells the product under.
    pub item_number: String,
    /// Names the product the first time its item number is recorded.
    #[serde(default)]
    pub name: String,
    /// How many were bought. Left out, it is 1.
    #[serde(default = "quantity_when_left_out")]
    pub quantity: i32,
    /// The price of the whole quantity in cents, before its discounts and
    /// tax.
    pub price_cents: i64,
    /// What the line's own discounts take off its price in cents, in all.
    #[serde(default)]
    pub discount_cents: i64,
}

#[derive(Serialize)]
pub struct Purchase {
    pub id: i32,
    pub kind: Kind,
    pub purchased_on: String,
    /// Only a Warehouse Purchase has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse: Option<String>,
    /// Only an Online Order has one, and shipping and fees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_number: Option<String>,
    pub membership: membership::Model,
    pub lines: Vec<PurchaseLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shipping_cents: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fees_cents: Option<i64>,
    pub order_discount_cents: i64,
    pub tax_cents: i64,
    pub total_cents: i64,
    /// Empty once the person who added the purchase has lost access.
    pub added_by: Option<String>,
    /// The number under the barcode of the receipt the purchase was
    /// imported from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipt_number: Option<String>,
    /// The document the purchase was read from, if it was imported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_from_document_id: Option<i32>,
    /// An imported purchase that does not count until a person approves it.
    pub needs_review: bool,
    /// Why it Needs Review, as found when it was imported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
}

#[derive(Serialize)]
pub struct PurchaseLine {
    pub id: i32,
    pub product: Product,
    pub quantity: i32,
    pub price_cents: i64,
    /// Only a line of an Online Order has progress.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
    pub discount_cents: i64,
    /// The line's share of the order-wide discount.
    pub order_discount_share_cents: i64,
    /// What the line cost after its discounts and its share of any
    /// order-wide discount, before tax, shipping and fees. A Cancelled
    /// quantity is not charged, so it costs nothing.
    pub price_paid_cents: i64,
    /// Money given back on the line since. Not a return, and not taken off
    /// Price Paid.
    pub price_adjustments: Vec<PriceAdjustment>,
    /// What the Price Adjustments add up to.
    #[serde(serialize_with = "cents")]
    pub price_adjustments_cents: i128,
}

/// A sum of amounts of cents, which is a whole number in the API.
fn cents<S: serde::Serializer>(cents: &i128, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_i64(i64::try_from(*cents).unwrap_or(i64::MAX))
}

/// A purchase as it appears in the list of purchases.
#[derive(Serialize)]
pub struct PurchaseSummary {
    pub id: i32,
    pub kind: Kind,
    pub purchased_on: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_number: Option<String>,
    pub membership: membership::Model,
    pub total_cents: i64,
    pub needs_review: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
}

/// A product with every purchase line for it.
#[derive(Serialize)]
pub struct ProductHistory {
    #[serde(flatten)]
    pub product: Product,
    pub purchase_lines: Vec<ProductPurchaseLine>,
}

#[derive(Serialize)]
pub struct ProductPurchaseLine {
    pub id: i32,
    pub purchase: PurchaseOfLine,
    pub quantity: i32,
    pub price_cents: i64,
    /// What the line cost after its discounts and its share of any
    /// order-wide discount, before tax, shipping and fees. This is what
    /// makes prices comparable between purchases.
    pub price_paid_cents: i64,
}

#[derive(Clone, Serialize)]
pub struct PurchaseOfLine {
    pub id: i32,
    pub purchased_on: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_number: Option<String>,
}

/// The warehouse of a Warehouse Purchase. An Online Order has none.
/// The warehouses offered for a Warehouse Purchase. A person can also type
/// one that is in neither list, such as a warehouse that opened since.
#[derive(Serialize)]
pub struct WarehouseChoices {
    /// The warehouses of the household's Warehouse Purchases, as recorded,
    /// the most recently bought in first.
    pub used: Vec<String>,
    /// Every Costco US warehouse.
    pub costco: &'static [Warehouse],
}

pub(super) fn warehouse_of(purchase: &purchase::Model) -> Option<String> {
    (purchase.kind == Kind::Warehouse).then(|| purchase.warehouse.clone())
}

pub(super) fn invalid<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(message.into()))
}

impl WarehousePurchaseDetails {
    /// Tidies what was entered and refuses what cannot be a purchase.
    fn checked(mut self) -> Result<(NaiveDate, Self), Error> {
        let purchased_on = date_of_purchase(&self.purchased_on)?;
        self.warehouse = self.warehouse.trim().to_owned();
        if self.warehouse.is_empty() {
            return invalid("Enter the warehouse.");
        }
        check_lines(&mut self.lines)?;
        check_order_discount(self.order_discount_cents, &self.lines)?;
        if self.tax_cents < 0 {
            return invalid("The tax cannot be less than zero.");
        }
        if self.total_cents < 0 {
            return invalid("The total cannot be less than zero.");
        }
        Ok((purchased_on, self))
    }
}

/// The date a person entered for a purchase.
pub(super) fn date_of_purchase(entered: &str) -> Result<NaiveDate, Error> {
    NaiveDate::parse_from_str(entered.trim(), "%Y-%m-%d")
        .or_else(|_| invalid("Enter the date of the purchase, for example 2026-01-15."))
}

/// Tidies the purchase lines a person entered and refuses what cannot be one.
pub(super) fn check_lines(lines: &mut [PurchaseLineDetails]) -> Result<(), Error> {
    if lines.is_empty() {
        return invalid("Enter at least one purchase line.");
    }
    for line in lines {
        line.item_number = line.item_number.trim().to_owned();
        line.name = line.name.trim().to_owned();
        if line.item_number.is_empty() {
            return invalid("Enter an item number for every purchase line.");
        }
        if line.quantity < 1 {
            return invalid(format!(
                "Enter a quantity of at least 1 for item number {}.",
                line.item_number
            ));
        }
        if line.price_cents < 0 {
            return invalid(format!(
                "The price of item number {} cannot be less than zero.",
                line.item_number
            ));
        }
        if line.discount_cents < 0 {
            return invalid(format!(
                "The discount on item number {} cannot be less than zero.",
                line.item_number
            ));
        }
        if line.discount_cents > line.price_cents {
            return invalid(format!(
                "The discount on item number {} cannot be more than its price of ${}.",
                line.item_number,
                money::dollars(line.price_cents)
            ));
        }
    }
    Ok(())
}

/// Refuses an order-wide discount that its checked lines cannot share.
pub(super) fn check_order_discount(
    order_discount_cents: i64,
    lines: &[PurchaseLineDetails],
) -> Result<(), Error> {
    if order_discount_cents < 0 {
        return invalid("The order-wide discount cannot be less than zero.");
    }
    // The sum of many amounts of cents can be too large for 64 bits.
    let after_line_discounts: i128 = lines
        .iter()
        .map(|line| i128::from(line.price_cents - line.discount_cents))
        .sum();
    if i128::from(order_discount_cents) > after_line_discounts {
        return invalid(format!(
            "The order-wide discount cannot be more than ${}, the sum of the purchase lines after their own discounts.",
            money::dollars(i64::try_from(after_line_discounts).unwrap_or(i64::MAX))
        ));
    }
    Ok(())
}

impl Corg {
    /// Records a Warehouse Purchase that `added_by` entered by hand.
    pub async fn record_warehouse_purchase(
        &self,
        added_by: &person::Model,
        details: WarehousePurchaseDetails,
    ) -> Result<Purchase, Error> {
        let (purchased_on, details) = details.checked()?;
        let transaction = self.db.begin().await?;
        require_membership(&transaction, details.membership_id).await?;
        let purchase = purchase::ActiveModel {
            kind: Set(Kind::Warehouse),
            purchased_on: Set(purchased_on),
            warehouse: Set(details.warehouse),
            membership_id: Set(details.membership_id),
            order_discount_cents: Set(details.order_discount_cents),
            tax_cents: Set(details.tax_cents),
            total_cents: Set(details.total_cents),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            ..Default::default()
        }
        .insert(&transaction)
        .await?;
        for (position, line) in details.lines.iter().enumerate() {
            if line.id.is_some() {
                return invalid("A new purchase cannot contain an existing purchase line.");
            }
            let product = product_numbered(&transaction, &line.item_number, &line.name).await?;
            new_line(purchase.id, product.id, position, line)
                .insert(&transaction)
                .await?;
        }
        let purchase = load_purchase(&transaction, purchase.id).await?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// Replaces what is recorded about a purchase. Lines given with their id
    /// stay the same purchase lines, lines without one are added, and lines
    /// left out are removed.
    pub async fn correct_purchase(
        &self,
        id: i32,
        details: WarehousePurchaseDetails,
    ) -> Result<Purchase, Error> {
        let (purchased_on, details) = details.checked()?;
        let transaction = self.db.begin().await?;
        // Nobody matches a return line to this purchase while it is corrected.
        if !lock_purchase(&transaction, id).await? {
            return Err(Error::NotFound("purchase"));
        }
        let purchase = purchase::Entity::find_by_id(id)
            .one(&transaction)
            .await?
            .ok_or(Error::NotFound("purchase"))?;
        if purchase.kind != Kind::Warehouse {
            return invalid(
                "This correction is only for a Warehouse Purchase. Correct an Online Order as an Online Order, with its order number, shipping and fees.",
            );
        }
        require_membership(&transaction, details.membership_id).await?;
        let mut purchase: purchase::ActiveModel = purchase.into();
        purchase.purchased_on = Set(purchased_on);
        purchase.warehouse = Set(details.warehouse);
        purchase.membership_id = Set(details.membership_id);
        purchase.order_discount_cents = Set(details.order_discount_cents);
        purchase.tax_cents = Set(details.tax_cents);
        purchase.total_cents = Set(details.total_cents);
        purchase.update(&transaction).await?;

        correct_lines(&transaction, id, Kind::Warehouse, &details.lines).await?;
        let purchase = load_purchase(&transaction, id).await?;
        // A corrected price or discount can leave less paid for a line than
        // its Price Adjustments gave back.
        price_adjustments::check_within_price_paid(&purchase)?;
        transaction.commit().await?;
        Ok(purchase)
    }

    /// The warehouses a Warehouse Purchase can be recorded in.
    pub async fn warehouse_choices(&self) -> Result<WarehouseChoices, Error> {
        // What is in Trash is not among the purchases.
        let purchases = purchase::Entity::find()
            .filter(purchase::Column::DeletedAt.is_null())
            .filter(purchase::Column::Kind.eq(Kind::Warehouse))
            .order_by_desc(purchase::Column::PurchasedOn)
            .order_by_desc(purchase::Column::Id)
            .all(&self.db)
            .await?;
        let mut used: Vec<String> = Vec::new();
        for purchase in purchases {
            // A photo does not always show the warehouse.
            if !purchase.warehouse.is_empty() && !used.contains(&purchase.warehouse) {
                used.push(purchase.warehouse);
            }
        }
        Ok(WarehouseChoices {
            used,
            costco: warehouses::all(),
        })
    }

    /// Every purchase in the household, newest first.
    pub async fn purchases(&self) -> Result<Vec<PurchaseSummary>, Error> {
        self.purchase_summaries(false).await
    }

    /// The purchases, newest first: all of them, or only those that Need
    /// Review.
    pub(super) async fn purchase_summaries(
        &self,
        only_needing_review: bool,
    ) -> Result<Vec<PurchaseSummary>, Error> {
        // What is in Trash is not among the purchases.
        let mut purchases = purchase::Entity::find().filter(purchase::Column::DeletedAt.is_null());
        if only_needing_review {
            purchases = purchases.filter(purchase::Column::NeedsReview.eq(true));
        }
        let purchases = purchases
            .order_by_desc(purchase::Column::PurchasedOn)
            .order_by_desc(purchase::Column::Id)
            .all(&self.db)
            .await?;
        summaries(&self.db, purchases).await
    }

    pub async fn purchase(&self, id: i32) -> Result<Purchase, Error> {
        load_purchase(&self.db, id).await
    }

    /// A product and every purchase line for it, newest purchase first.
    pub async fn product(&self, id: i32) -> Result<ProductHistory, Error> {
        let product = product::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("product"))?;
        let product = products::described(&self.db, vec![product])
            .await?
            .remove(&id)
            .ok_or(Error::NotFound("product"))?;
        let lines = purchase_line::Entity::find()
            .filter(purchase_line::Column::ProductId.eq(id))
            .all(&self.db)
            .await?;
        let purchases: HashMap<i32, purchase::Model> = purchase::Entity::find()
            .filter(purchase::Column::Id.is_in(lines.iter().map(|line| line.purchase_id)))
            .filter(purchase::Column::DeletedAt.is_null())
            .all(&self.db)
            .await?
            .into_iter()
            .map(|purchase| (purchase.id, purchase))
            .collect();
        // Price Paid depends on the other lines of the same purchase.
        let mut lines_of_purchases: HashMap<i32, Vec<purchase_line::Model>> = HashMap::new();
        let all_lines = purchase_line::Entity::find()
            .filter(purchase_line::Column::PurchaseId.is_in(purchases.keys().copied()))
            .order_by_asc(purchase_line::Column::Position)
            .order_by_asc(purchase_line::Column::Id)
            .all(&self.db)
            .await?;
        for line in all_lines {
            lines_of_purchases
                .entry(line.purchase_id)
                .or_default()
                .push(line);
        }
        let price_paid: HashMap<i32, i64> = lines_of_purchases
            .iter()
            .filter_map(|(purchase_id, lines)| Some((purchases.get(purchase_id)?, lines)))
            .flat_map(|(purchase, lines)| {
                let paid = paid_for_lines(purchase, lines);
                lines
                    .iter()
                    .zip(paid)
                    .map(|(line, paid)| (line.id, paid.price_paid_cents))
            })
            .collect();
        let mut lines: Vec<_> = lines
            .into_iter()
            .filter_map(|line| Some((purchases.get(&line.purchase_id)?, line)))
            .collect();
        lines.sort_by(|(purchase, line), (other_purchase, other_line)| {
            (other_purchase.purchased_on, other_purchase.id)
                .cmp(&(purchase.purchased_on, purchase.id))
                .then(line.position.cmp(&other_line.position))
        });
        let purchase_lines = lines
            .into_iter()
            .map(|(purchase, line)| ProductPurchaseLine {
                id: line.id,
                purchase: PurchaseOfLine {
                    id: purchase.id,
                    purchased_on: purchase.purchased_on.to_string(),
                    warehouse: warehouse_of(purchase),
                    order_number: purchase.order_number.clone(),
                },
                quantity: line.quantity,
                price_cents: line.price_cents,
                price_paid_cents: price_paid.get(&line.id).copied().unwrap_or_default(),
            })
            .collect();
        Ok(ProductHistory {
            product,
            purchase_lines,
        })
    }
}

/// Replaces the lines of a purchase with those a person entered. Lines given
/// with their id stay the same purchase lines, lines without one are added,
/// and lines left out are removed with their Price Adjustments.
///
/// A line with confirmed return lines stays, keeps its product and keeps at
/// least the quantity that was returned: Kept is never negative, and a
/// return line is matched to a purchase line of the same product.
///
/// On an Online Order a new line starts Ordered, and a line that stays
/// keeps its progress: see [`Progress::with_quantity`].
pub(super) async fn correct_lines(
    db: &impl ConnectionTrait,
    purchase_id: i32,
    kind: Kind,
    lines: &[PurchaseLineDetails],
) -> Result<(), Error> {
    let online = kind == Kind::Online;
    let mut removed: HashMap<i32, purchase_line::Model> = purchase_line::Entity::find()
        .filter(purchase_line::Column::PurchaseId.eq(purchase_id))
        .all(db)
        .await?
        .into_iter()
        .map(|line| (line.id, line))
        .collect();
    let returned = returned_quantities(db).await?;
    for (position, line) in lines.iter().enumerate() {
        let product = product_numbered(db, &line.item_number, &line.name).await?;
        let mut corrected = new_line(purchase_id, product.id, position, line);
        let Some(line_id) = line.id else {
            if online {
                Progress::ordered(line.quantity).set_on(&mut corrected);
            }
            corrected.insert(db).await?;
            continue;
        };
        let Some(recorded) = removed.remove(&line_id) else {
            return invalid("A purchase line does not belong to this purchase.");
        };
        if online {
            // What is Delivered is taken away last, so it stays at least
            // what was returned whenever the quantity does.
            Progress::of(&recorded)
                .with_quantity(recorded.quantity, line.quantity)
                .set_on(&mut corrected);
        }
        let returned = returned.get(&line_id).copied().unwrap_or(0);
        if returned > 0 && recorded.product_id != product.id {
            return invalid(format!(
                "The purchase line for item number {} has confirmed return lines, so you cannot correct its item number. Undo the matches first.",
                item_number_of(db, recorded.product_id).await?
            ));
        }
        if i64::from(line.quantity) < returned {
            return invalid(format!(
                "{returned} of the purchase line for item number {} are on confirmed return lines, so its quantity cannot be less than {returned}. Undo the matches first.",
                line.item_number
            ));
        }
        corrected.id = Set(line_id);
        corrected.update(db).await?;
    }
    let mut returned_from: Vec<&purchase_line::Model> = removed
        .values()
        .filter(|line| returned.contains_key(&line.id))
        .collect();
    returned_from.sort_by_key(|line| line.position);
    if let Some(line) = returned_from.first() {
        return invalid(format!(
            "The purchase line for item number {} has confirmed return lines, so you cannot remove it. Undo the matches first.",
            item_number_of(db, line.product_id).await?
        ));
    }
    if !removed.is_empty() {
        price_adjustments::remove_with_lines(db, removed.keys().copied()).await?;
        purchase_line::Entity::delete_many()
            .filter(purchase_line::Column::Id.is_in(removed.into_keys()))
            .exec(db)
            .await?;
    }
    Ok(())
}

async fn item_number_of(db: &impl ConnectionTrait, product_id: i32) -> Result<String, Error> {
    let product = product::Entity::find_by_id(product_id)
        .one(db)
        .await?
        .ok_or(Error::NotFound("product"))?;
    Ok(product.item_number)
}

/// Purchases as the lists show them, in the order given.
pub(super) async fn summaries(
    db: &impl ConnectionTrait,
    purchases: Vec<purchase::Model>,
) -> Result<Vec<PurchaseSummary>, Error> {
    let memberships: HashMap<i32, membership::Model> = membership::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .map(|membership| (membership.id, membership))
        .collect();
    Ok(purchases
        .into_iter()
        .filter_map(|purchase| {
            Some(PurchaseSummary {
                id: purchase.id,
                kind: purchase.kind,
                purchased_on: purchase.purchased_on.to_string(),
                warehouse: warehouse_of(&purchase),
                order_number: purchase.order_number,
                membership: memberships.get(&purchase.membership_id)?.clone(),
                total_cents: purchase.total_cents,
                needs_review: purchase.needs_review,
                review_note: purchase.review_note,
            })
        })
        .collect())
}

pub(super) async fn require_membership(db: &impl ConnectionTrait, id: i32) -> Result<(), Error> {
    match membership::Entity::find_by_id(id).one(db).await? {
        Some(_) => Ok(()),
        None => Err(not_a_membership()),
    }
}

/// Why a purchase, a return or an import is refused when what was given as
/// its membership is not one of the household's.
pub fn not_a_membership() -> Error {
    Error::Invalid("Select one of the household's memberships.".to_owned())
}

/// The product with an item number, added under `name` if this is the first
/// line for it.
pub(super) async fn product_numbered(
    db: &impl ConnectionTrait,
    item_number: &str,
    name: &str,
) -> Result<product::Model, Error> {
    let find = || {
        product::Entity::find()
            .filter(product::Column::ItemNumber.eq(item_number))
            .one(db)
    };
    if let Some(product) = find().await? {
        return Ok(product);
    }
    if name.is_empty() {
        return invalid(format!("Enter a name for item number {item_number}."));
    }
    // Someone else may add the same product at this moment. Their product
    // then serves both.
    let added = product::Entity::insert(product::ActiveModel {
        item_number: Set(item_number.to_owned()),
        name: Set(name.to_owned()),
        receipt_name: Set(name.to_owned()),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::column(product::Column::ItemNumber)
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(db)
    .await;
    match added {
        Ok(_) | Err(DbErr::RecordNotInserted) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(find()
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("product {item_number}")))?)
}

pub(super) fn new_line(
    purchase_id: i32,
    product_id: i32,
    position: usize,
    line: &PurchaseLineDetails,
) -> purchase_line::ActiveModel {
    purchase_line::ActiveModel {
        purchase_id: Set(purchase_id),
        product_id: Set(product_id),
        position: Set(position as i32),
        quantity: Set(line.quantity),
        price_cents: Set(line.price_cents),
        discount_cents: Set(line.discount_cents),
        ..Default::default()
    }
}

/// What a purchase line cost.
pub(super) struct Paid {
    /// The line's share of the order-wide discount.
    order_discount_share_cents: i64,
    /// Price Paid: what was charged for the line after its discounts and
    /// that share, before tax, shipping and fees.
    pub(super) price_paid_cents: i64,
}

/// What each line of a purchase cost, in the order of `lines`, which must
/// be all the lines of the purchase.
///
/// A Cancelled quantity is not charged. So a line is charged its price
/// after its own discounts for the part of its quantity that is not
/// Cancelled, and the order-wide discount is shared in proportion to what
/// the lines were charged: a wholly Cancelled line takes no share and its
/// Price Paid is zero. The discount never takes off more than was charged.
pub(super) fn paid_for_lines(
    purchase: &purchase::Model,
    lines: &[purchase_line::Model],
) -> Vec<Paid> {
    let charged: Vec<i64> = lines
        .iter()
        .map(|line| {
            money::part_charged(
                line.price_cents - line.discount_cents,
                line.quantity - line.cancelled_quantity,
                line.quantity,
            )
        })
        .collect();
    // The sum of many amounts of cents can be too large for 64 bits.
    let all_charged: i128 = charged.iter().map(|cents| i128::from(*cents)).sum();
    let discount = i128::from(purchase.order_discount_cents).min(all_charged);
    let shares = money::shares(i64::try_from(discount).unwrap_or(i64::MAX), &charged);
    charged
        .into_iter()
        .zip(shares)
        .map(|(charged, share)| Paid {
            order_discount_share_cents: share,
            price_paid_cents: charged - share,
        })
        .collect()
}

/// A purchase with its lines. One that is in Trash is not found, so
/// nothing that ends by loading the purchase can change it there.
pub(super) async fn load_purchase(db: &impl ConnectionTrait, id: i32) -> Result<Purchase, Error> {
    let purchase = purchase::Entity::find_by_id(id)
        .filter(purchase::Column::DeletedAt.is_null())
        .one(db)
        .await?
        .ok_or(Error::NotFound("purchase"))?;
    described(db, purchase).await
}

/// A purchase with its lines, whether or not it is in Trash.
pub(super) async fn described(
    db: &impl ConnectionTrait,
    purchase: purchase::Model,
) -> Result<Purchase, Error> {
    let id = purchase.id;
    let membership = membership::Entity::find_by_id(purchase.membership_id)
        .one(db)
        .await?
        .ok_or(Error::NotFound("membership"))?;
    let added_by = match purchase.added_by_person_id {
        Some(person_id) => person::Entity::find_by_id(person_id)
            .one(db)
            .await?
            .map(|person| person.name),
        None => None,
    };
    let lines = purchase_line::Entity::find()
        .filter(purchase_line::Column::PurchaseId.eq(id))
        .order_by_asc(purchase_line::Column::Position)
        .order_by_asc(purchase_line::Column::Id)
        .all(db)
        .await?;
    let products = product::Entity::find()
        .filter(product::Column::Id.is_in(lines.iter().map(|line| line.product_id)))
        .all(db)
        .await?;
    let products = products::described(db, products).await?;
    let online = purchase.kind == Kind::Online;
    let paid = paid_for_lines(&purchase, &lines);
    let mut adjustments = price_adjustments::of_lines(db, lines.iter().map(|line| line.id)).await?;
    let lines = lines
        .into_iter()
        .zip(paid)
        .filter_map(|(line, paid)| {
            let price_adjustments = adjustments.remove(&line.id).unwrap_or_default();
            Some(PurchaseLine {
                id: line.id,
                product: products.get(&line.product_id)?.clone(),
                quantity: line.quantity,
                price_cents: line.price_cents,
                progress: online.then(|| Progress::of(&line)),
                discount_cents: line.discount_cents,
                order_discount_share_cents: paid.order_discount_share_cents,
                price_paid_cents: paid.price_paid_cents,
                // The sum of many amounts of cents can be too large for 64 bits.
                price_adjustments_cents: price_adjustments
                    .iter()
                    .map(|adjustment| i128::from(adjustment.amount_cents))
                    .sum(),
                price_adjustments,
            })
        })
        .collect();
    Ok(Purchase {
        id: purchase.id,
        kind: purchase.kind,
        purchased_on: purchase.purchased_on.to_string(),
        warehouse: warehouse_of(&purchase),
        order_number: purchase.order_number,
        membership,
        lines,
        shipping_cents: online.then_some(purchase.shipping_cents),
        fees_cents: online.then_some(purchase.fees_cents),
        order_discount_cents: purchase.order_discount_cents,
        tax_cents: purchase.tax_cents,
        total_cents: purchase.total_cents,
        added_by,
        receipt_number: purchase.receipt_number,
        read_from_document_id: purchase.read_from_document_id,
        needs_review: purchase.needs_review,
        review_note: purchase.review_note,
    })
}
