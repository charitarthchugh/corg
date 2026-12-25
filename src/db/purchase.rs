use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "purchase")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub kind: Kind,
    pub purchased_on: Date,
    /// Empty for an Online Order.
    pub warehouse: String,
    /// Only an Online Order has one.
    #[sea_orm(unique)]
    pub order_number: Option<String>,
    pub membership_id: i32,
    pub shipping_cents: i64,
    pub fees_cents: i64,
    /// The discount on the purchase as a whole, shared between its lines.
    pub order_discount_cents: i64,
    pub tax_cents: i64,
    pub total_cents: i64,
    /// Empty once the person who added the purchase has lost access.
    pub added_by_person_id: Option<i32>,
    pub added_at: DateTimeUtc,
    /// The number under the barcode of the receipt the purchase was
    /// imported from. A purchase entered by hand has none.
    #[sea_orm(unique)]
    pub receipt_number: Option<String>,
    /// An imported purchase that a person must check before it counts.
    pub needs_review: bool,
    /// Why the purchase Needs Review, as found when it was imported.
    pub review_note: Option<String>,
    /// The document the purchase was read from: for an Online Order that
    /// later imports changed, the newest of those. Empty for a purchase
    /// entered by hand, and for one imported before Corg remembered this.
    #[serde(default)]
    pub read_from_document_id: Option<i32>,
    /// When the purchase was deleted. Empty unless it is in Trash.
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(
    Copy, Clone, Debug, PartialEq, Eq, EnumIter, DeriveActiveEnum, Serialize, serde::Deserialize,
)]
#[sea_orm(rs_type = "String", db_type = "Text")]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[sea_orm(string_value = "warehouse")]
    Warehouse,
    #[sea_orm(string_value = "online")]
    Online,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
