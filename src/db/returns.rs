use sea_orm::entity::prelude::*;

/// A return. The table is called `return`, which Rust keeps for itself.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "return")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub returned_on: Date,
    pub membership_id: i32,
    /// What Costco gave back for the whole return.
    pub refund_total_cents: i64,
    /// Empty once the person who added the return has lost access.
    pub added_by_person_id: Option<i32>,
    pub added_at: DateTimeUtc,
    /// The number under the barcode of the receipt the return was imported
    /// from. A return entered by hand has none.
    #[sea_orm(unique)]
    pub receipt_number: Option<String>,
    /// An imported return that a person must check before it counts.
    pub needs_review: bool,
    /// Why the return Needs Review, as found when it was imported.
    pub review_note: Option<String>,
    /// The document the return was read from. Empty for a return entered
    /// by hand, and for one imported before Corg remembered this.
    #[serde(default)]
    pub read_from_document_id: Option<i32>,
    /// When the return was deleted. Empty unless it is in Trash.
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
