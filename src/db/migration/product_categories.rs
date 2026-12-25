use sea_orm_migration::{prelude::*, schema::*};

pub struct CategoriseProducts;

impl MigrationName for CategoriseProducts {
    fn name(&self) -> &str {
        "m20261221_000007_categorise_products"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for CategoriseProducts {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("category")
                    .col(pk_auto("id"))
                    .col(string_uniq("name"))
                    .to_owned(),
            )
            .await?;
        // SQLite adds one column at a time, and cannot add a foreign key to
        // a table that exists. Categories are never deleted, so a product's
        // category always exists without one.
        for column in [
            string("receipt_name").default("").to_owned(),
            integer_null("category_id"),
            boolean("is_service").default(false).to_owned(),
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table("product")
                        .add_column(column)
                        .to_owned(),
                )
                .await?;
        }
        // Until now a product's name was the text on its first receipt.
        manager
            .exec_stmt(
                Query::update()
                    .table("product")
                    .value("receipt_name", Expr::col("name"))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in ["is_service", "category_id", "receipt_name"] {
            manager
                .alter_table(
                    Table::alter()
                        .table("product")
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        manager
            .drop_table(Table::drop().table("category").to_owned())
            .await
    }
}
