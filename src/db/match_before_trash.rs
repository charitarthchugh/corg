use sea_orm::entity::prelude::*;

/// The confirmed match a return line had when its return, or the purchase
/// it was matched to, moved to Trash.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "match_before_trash")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    #[sea_orm(unique)]
    pub return_line_id: i32,
    /// Empty once the purchase line no longer exists.
    pub purchase_line_id: Option<i32>,
    /// Who confirmed the match. Empty once they have lost access.
    pub matched_by_person_id: Option<i32>,
    pub matched_at: Option<DateTimeUtc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
