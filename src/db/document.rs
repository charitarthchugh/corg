use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, serde::Serialize, serde::Deserialize)]
#[sea_orm(table_name = "document")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    /// A document belongs to a purchase or to a return: one of the two is set.
    pub purchase_id: Option<i32>,
    pub return_id: Option<i32>,
    /// What the file was called when it was attached.
    pub name: String,
    /// What the contents of the file were found to be.
    pub media_type: MediaType,
    pub size_bytes: i64,
    /// The name of the file in the document folder.
    #[sea_orm(unique)]
    pub stored_as: String,
    /// Empty once the person who attached the document has lost access.
    pub added_by_person_id: Option<i32>,
    pub added_at: DateTimeUtc,
}

/// The kinds of file that can be a document.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, EnumIter, DeriveActiveEnum, Serialize, serde::Deserialize,
)]
#[sea_orm(rs_type = "String", db_type = "Text")]
pub enum MediaType {
    #[sea_orm(string_value = "application/pdf")]
    #[serde(rename = "application/pdf")]
    Pdf,
    #[sea_orm(string_value = "image/jpeg")]
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[sea_orm(string_value = "image/png")]
    #[serde(rename = "image/png")]
    Png,
    /// A saved Costco page that a purchase was imported from. It is kept
    /// as text to read, never as a page to show.
    #[sea_orm(string_value = "text/html")]
    #[serde(rename = "text/html")]
    Html,
}

impl MediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Html => "text/html",
        }
    }
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
