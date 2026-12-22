use sea_orm::entity::prelude::*;

/// A browser extension that a person has connected to the installation.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "extension_connection")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// The person the extension saves pages as.
    pub person_id: i32,
    /// What the person calls it, to tell their connections apart.
    pub name: String,
    /// The connection code itself is never stored, so a copy of the
    /// database cannot be used to save pages.
    #[sea_orm(unique)]
    pub code_hash: String,
    pub connected_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::person::Entity",
        from = "Column::PersonId",
        to = "super::person::Column::Id",
        on_delete = "Cascade"
    )]
    Person,
}

impl Related<super::person::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Person.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
