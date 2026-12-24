use sea_orm::entity::prelude::*;

/// A program that a person has connected to the installation with a
/// connection code: a browser extension or an AI client.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "extension_connection")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// The person the program acts as.
    pub person_id: i32,
    /// What the code is for. A backup from before AI clients has none: its
    /// connections are all of the extension.
    #[serde(default)]
    pub kind: Kind,
    /// What the person calls it, to tell their connections apart.
    pub name: String,
    /// The connection code itself is never stored, so a copy of the
    /// database cannot be used to connect.
    #[sea_orm(unique)]
    pub code_hash: String,
    pub connected_at: DateTimeUtc,
}

/// The kind of program a connection is for. Its code works for that kind
/// only.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    EnumIter,
    DeriveActiveEnum,
    serde::Serialize,
    serde::Deserialize,
)]
#[sea_orm(rs_type = "String", db_type = "Text")]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The browser extension, which saves pages and does nothing else.
    #[default]
    #[sea_orm(string_value = "extension")]
    Extension,
    /// An AI client, which uses the tools of the MCP server.
    #[sea_orm(string_value = "ai_client")]
    AiClient,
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
