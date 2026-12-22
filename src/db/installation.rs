use sea_orm::entity::prelude::*;

/// The only id this table may hold. Setup inserts it, so the primary key lets
/// setup succeed once, however many people try at the same moment.
pub const ONLY_ID: i32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "installation")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i32,
    pub set_up_at: DateTimeUtc,
    pub household_name: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
