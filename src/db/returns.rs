use sea_orm::entity::prelude::*;

/// A return. The table is called `return`, which Rust keeps for itself.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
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
    /// When the return was deleted. Empty unless it is in Trash.
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
