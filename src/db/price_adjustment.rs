use sea_orm::entity::prelude::*;

/// Money given back on a purchase line whose goods the household keeps.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "price_adjustment")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub purchase_line_id: i32,
    pub adjusted_on: Date,
    pub amount_cents: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
