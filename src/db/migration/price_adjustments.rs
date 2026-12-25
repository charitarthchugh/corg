use sea_orm_migration::{prelude::*, schema::*};

pub struct RecordPriceAdjustments;

impl MigrationName for RecordPriceAdjustments {
    fn name(&self) -> &str {
        "m20261221_000013_record_price_adjustments"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for RecordPriceAdjustments {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // A Price Adjustment belongs to one purchase line and goes with it.
        manager
            .create_table(
                Table::create()
                    .table("price_adjustment")
                    .col(pk_auto("id"))
                    .col(integer("purchase_line_id"))
                    .col(date("adjusted_on"))
                    .col(big_integer("amount_cents"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("price_adjustment", "purchase_line_id")
                            .to("purchase_line", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("price_adjustment").to_owned())
            .await
    }
}
