use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "purchase_line")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub purchase_id: i32,
    pub product_id: i32,
    /// Where the line comes on its purchase, counting from 0.
    pub position: i32,
    pub quantity: i32,
    /// The price of the whole quantity, before tax.
    pub price_cents: i64,
    /// What the line's own discounts took off its price.
    pub discount_cents: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
