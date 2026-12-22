use sea_orm_migration::{prelude::*, schema::*};

pub struct RecordWarehousePurchases;

impl MigrationName for RecordWarehousePurchases {
    fn name(&self) -> &str {
        "m20261221_000005_record_warehouse_purchases"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for RecordWarehousePurchases {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("membership")
                    .col(pk_auto("id"))
                    .col(string("name"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table("product")
                    .col(pk_auto("id"))
                    .col(string_uniq("item_number"))
                    .col(string("name"))
                    .to_owned(),
            )
            .await?;
        // Money is whole US cents. A purchase outlives the sign-in of the
        // person who added it.
        manager
            .create_table(
                Table::create()
                    .table("purchase")
                    .col(pk_auto("id"))
                    .col(string("kind"))
                    .col(date("purchased_on"))
                    .col(string("warehouse"))
                    .col(integer("membership_id"))
                    .col(big_integer("tax_cents"))
                    .col(big_integer("total_cents"))
                    .col(integer_null("added_by_person_id"))
                    .col(timestamp_with_time_zone("added_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("purchase", "membership_id")
                            .to("membership", "id"),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("purchase", "added_by_person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table("purchase_line")
                    .col(pk_auto("id"))
                    .col(integer("purchase_id"))
                    .col(integer("product_id"))
                    .col(integer("position"))
                    .col(integer("quantity"))
                    .col(big_integer("price_cents"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("purchase_line", "purchase_id")
                            .to("purchase", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("purchase_line", "product_id")
                            .to("product", "id"),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["purchase_line", "purchase", "product", "membership"] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        Ok(())
    }
}
