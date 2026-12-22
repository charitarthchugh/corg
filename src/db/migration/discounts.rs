use sea_orm_migration::{prelude::*, schema::*};

pub struct RecordDiscounts;

impl MigrationName for RecordDiscounts {
    fn name(&self) -> &str {
        "m20261221_000006_record_discounts"
    }
}

/// The tables that gain a discount, each with its column. Purchases recorded
/// before discounts could be have none.
const DISCOUNTS: [(&str, &str); 2] = [
    ("purchase_line", "discount_cents"),
    ("purchase", "order_discount_cents"),
];

#[async_trait::async_trait]
impl MigrationTrait for RecordDiscounts {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (table, column) in DISCOUNTS {
            manager
                .alter_table(
                    Table::alter()
                        .table(table)
                        .add_column(big_integer(column).default(0))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (table, column) in DISCOUNTS {
            manager
                .alter_table(Table::alter().table(table).drop_column(column).to_owned())
                .await?;
        }
        Ok(())
    }
}
