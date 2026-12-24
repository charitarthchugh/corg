use sea_orm_migration::{prelude::*, schema::*};

pub struct RememberDocumentsReadFrom;

impl MigrationName for RememberDocumentsReadFrom {
    fn name(&self) -> &str {
        "m20261224_000024_remember_documents_read_from"
    }
}

/// An imported purchase or return points to the document it was read from
/// (ADR 0007). What was imported before this points to none.
///
/// The column has no foreign key: a document already refers to its purchase
/// or return, and two tables that refer to each other cannot be filled one
/// after the other, as restoring a backup does. Corg keeps the document for
/// as long as its purchase or return exists.
#[async_trait::async_trait]
impl MigrationTrait for RememberDocumentsReadFrom {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["purchase", "return"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(table)
                        .add_column(integer_null("read_from_document_id"))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["purchase", "return"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(table)
                        .drop_column("read_from_document_id")
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
