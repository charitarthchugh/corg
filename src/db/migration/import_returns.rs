use sea_orm_migration::{prelude::*, schema::*};

pub struct ImportReturns;

impl MigrationName for ImportReturns {
    fn name(&self) -> &str {
        "m20261221_000016_import_returns"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for ImportReturns {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // SQLite adds one column at a time.
        for column in [
            string_null("receipt_number"),
            boolean("needs_review").default(false).to_owned(),
            text_null("review_note"),
        ] {
            manager
                .alter_table(Table::alter().table("return").add_column(column).to_owned())
                .await?;
        }
        // The number under the barcode of a return's receipt. Only an
        // imported return has one, and no two share one: it is how a
        // receipt that is imported again is recognised.
        manager
            .create_index(
                Index::create()
                    .name("return_receipt_number")
                    .table("return")
                    .col("receipt_number")
                    .unique()
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("return_receipt_number")
                    .table("return")
                    .to_owned(),
            )
            .await?;
        for column in ["review_note", "needs_review", "receipt_number"] {
            manager
                .alter_table(
                    Table::alter()
                        .table("return")
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
