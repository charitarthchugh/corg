use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "return_line")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub return_id: i32,
    pub product_id: i32,
    /// Where the line comes on its return, counting from 0.
    pub position: i32,
    pub quantity: i32,
    /// What Costco gave back for the whole quantity.
    pub refund_cents: i64,
    /// The purchase line a person confirmed the goods came from. Empty
    /// while the return line is Unmatched.
    pub purchase_line_id: Option<i32>,
    /// Who confirmed the match. Empty once they have lost access.
    pub matched_by_person_id: Option<i32>,
    pub matched_at: Option<DateTimeUtc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
