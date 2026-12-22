use sea_orm_migration::{prelude::*, schema::*};

pub struct RecordReturns;

impl MigrationName for RecordReturns {
    fn name(&self) -> &str {
        "m20261221_000011_record_returns"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for RecordReturns {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Money is whole US cents. A return outlives the sign-in of the
        // person who added it.
        manager
            .create_table(
                Table::create()
                    .table("return")
                    .col(pk_auto("id"))
                    .col(date("returned_on"))
                    .col(integer("membership_id"))
                    .col(big_integer("refund_total_cents"))
                    .col(integer_null("added_by_person_id"))
                    .col(timestamp_with_time_zone("added_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("return", "membership_id")
                            .to("membership", "id"),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("return", "added_by_person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await?;
        // A return line has a purchase line only once a person has confirmed
        // the match. Until then it is Unmatched. A purchase line with a
        // confirmed match cannot be deleted from under it.
        manager
            .create_table(
                Table::create()
                    .table("return_line")
                    .col(pk_auto("id"))
                    .col(integer("return_id"))
                    .col(integer("product_id"))
                    .col(integer("position"))
                    .col(integer("quantity"))
                    .col(big_integer("refund_cents"))
                    .col(integer_null("purchase_line_id"))
                    .col(integer_null("matched_by_person_id"))
                    .col(timestamp_with_time_zone_null("matched_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("return_line", "return_id")
                            .to("return", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("return_line", "product_id")
                            .to("product", "id"),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("return_line", "purchase_line_id")
                            .to("purchase_line", "id"),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("return_line", "matched_by_person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("return_line_purchase_line")
                    .table("return_line")
                    .col("purchase_line_id")
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["return_line", "return"] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        Ok(())
    }
}
