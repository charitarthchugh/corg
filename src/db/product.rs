use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "product")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// The number Costco sells the product under.
    #[sea_orm(unique)]
    pub item_number: String,
    /// What the household calls the product. A person can correct it.
    pub name: String,
    /// The text first printed for the product on a receipt. It never changes.
    pub receipt_name: String,
    /// The product's one category, if a person has given it one.
    pub category_id: Option<i32>,
    /// Whether the product is a service, which cannot be kept or returned.
    pub is_service: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
