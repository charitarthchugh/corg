use sea_orm::DatabaseBackend;
use sea_orm_migration::{prelude::*, schema::*};

pub struct AttachDocumentsToReturns;

impl MigrationName for AttachDocumentsToReturns {
    fn name(&self) -> &str {
        "m20261221_000012_attach_documents_to_returns"
    }
}

/// The columns a document had before it could belong to a return.
const COLUMNS: [&str; 8] = [
    "id",
    "purchase_id",
    "name",
    "media_type",
    "size_bytes",
    "stored_as",
    "added_by_person_id",
    "added_at",
];

/// A document belongs to a purchase or to a return, so `purchase_id` may
/// now be empty and `return_id` is new.
#[async_trait::async_trait]
impl MigrationTrait for AttachDocumentsToReturns {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // One of the exceptions that ADR 0003 lists: SQLite cannot make an
        // existing column optional, nor add a foreign key to a table.
        if manager.get_database_backend() == DatabaseBackend::Sqlite {
            return rebuild_for_sqlite(manager).await;
        }
        manager
            .alter_table(
                Table::alter()
                    .table("document")
                    .modify_column(integer_null("purchase_id"))
                    .add_column(integer_null("return_id"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("document_return_id_fkey")
                    .from("document", "return_id")
                    .to("return", "id")
                    .on_delete(ForeignKeyAction::Cascade)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, _: &SchemaManager) -> Result<(), DbErr> {
        // The documents of returns have no place in the table as it was.
        Err(DbErr::Migration(
            "documents of returns cannot be taken away again".to_owned(),
        ))
    }
}

/// SQLite cannot let an existing column be empty, or add a foreign key to a
/// table. So the documents move to a new table that takes the old one's name.
async fn rebuild_for_sqlite(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    manager
        .create_table(
            Table::create()
                .table("document_of_purchase_or_return")
                .col(pk_auto("id"))
                .col(integer_null("purchase_id"))
                .col(integer_null("return_id"))
                .col(string("name"))
                .col(string("media_type"))
                .col(big_integer("size_bytes"))
                .col(string_uniq("stored_as"))
                .col(integer_null("added_by_person_id"))
                .col(timestamp_with_time_zone("added_at"))
                .foreign_key(
                    ForeignKey::create()
                        .from("document_of_purchase_or_return", "purchase_id")
                        .to("purchase", "id")
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from("document_of_purchase_or_return", "return_id")
                        .to("return", "id")
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from("document_of_purchase_or_return", "added_by_person_id")
                        .to("person", "id")
                        .on_delete(ForeignKeyAction::SetNull),
                )
                .to_owned(),
        )
        .await?;
    let mut existing = Query::select();
    existing.columns(COLUMNS).from("document");
    let mut copy = Query::insert();
    copy.into_table("document_of_purchase_or_return")
        .columns(COLUMNS)
        .select_from(existing)
        .map_err(|error| DbErr::Migration(error.to_string()))?;
    manager.execute(copy).await?;
    manager
        .drop_table(Table::drop().table("document").to_owned())
        .await?;
    manager
        .rename_table(
            Table::rename()
                .table("document_of_purchase_or_return", "document")
                .to_owned(),
        )
        .await
}
