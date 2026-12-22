use sea_orm_migration::{prelude::*, schema::*};

pub struct RecordOnlineOrders;

impl MigrationName for RecordOnlineOrders {
    fn name(&self) -> &str {
        "m20261221_000008_record_online_orders"
    }
}

/// How much of a purchase line's quantity is at each stage of its progress.
const PROGRESS: [&str; 4] = [
    "ordered_quantity",
    "shipped_quantity",
    "delivered_quantity",
    "cancelled_quantity",
];

#[async_trait::async_trait]
impl MigrationTrait for RecordOnlineOrders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // SQLite adds one column at a time.
        for column in [
            string_null("order_number"),
            big_integer("shipping_cents").default(0).to_owned(),
            big_integer("fees_cents").default(0).to_owned(),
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
        // Only an Online Order has an order number, and no two share one.
        manager
            .create_index(
                Index::create()
                    .name("purchase_order_number")
                    .table("purchase")
                    .col("order_number")
                    .unique()
                    .to_owned(),
            )
            .await?;
        for column in PROGRESS {
            manager
                .alter_table(
                    Table::alter()
                        .table("purchase_line")
                        .add_column(integer(column).default(0))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in PROGRESS {
            manager
                .alter_table(
                    Table::alter()
                        .table("purchase_line")
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        manager
            .drop_index(
                Index::drop()
                    .name("purchase_order_number")
                    .table("purchase")
                    .to_owned(),
            )
            .await?;
        for column in ["fees_cents", "shipping_cents", "order_number"] {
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
