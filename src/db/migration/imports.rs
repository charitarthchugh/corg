use sea_orm_migration::{prelude::*, schema::*};

pub struct ImportPurchases;

impl MigrationName for ImportPurchases {
    fn name(&self) -> &str {
        "m20261221_000014_import_purchases"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for ImportPurchases {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // SQLite adds one column at a time.
        for column in [
            string_null("receipt_number"),
            boolean("needs_review").default(false).to_owned(),
            text_null("review_note"),
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table("purchase")
                        .add_column(column)
                        .to_owned(),
                )
                .await?;
        }
        // The number under a receipt's barcode. Only an imported Warehouse
        // Purchase has one, and no two share one: it is how a receipt that
        // is imported again is recognised.
        manager
            .create_index(
                Index::create()
                    .name("purchase_receipt_number")
                    .table("purchase")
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
                    .name("purchase_receipt_number")
                    .table("purchase")
                    .to_owned(),
            )
            .await?;
        for column in ["review_note", "needs_review", "receipt_number"] {
            manager
                .alter_table(
                    Table::alter()
                        .table("purchase")
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
