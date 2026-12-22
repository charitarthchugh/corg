use sea_orm_migration::{prelude::*, schema::*};

pub struct MoveToTrash;

impl MigrationName for MoveToTrash {
    fn name(&self) -> &str {
        "m20261222_000022_move_to_trash"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for MoveToTrash {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // A purchase or return is in Trash from the moment it was deleted.
        for table in ["purchase", "return"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(table)
                        .add_column(timestamp_with_time_zone_null("deleted_at"))
                        .to_owned(),
                )
                .await?;
        }
        // The confirmed match a return line had when its return, or the
        // purchase it was matched to, moved to Trash. Restoring brings the
        // match back if it is still valid. The purchase line is empty once
        // it no longer exists.
        manager
            .create_table(
                Table::create()
                    .table("match_before_trash")
                    .col(pk_auto("id"))
                    .col(integer_uniq("return_line_id"))
                    .col(integer_null("purchase_line_id"))
                    .col(integer_null("matched_by_person_id"))
                    .col(timestamp_with_time_zone_null("matched_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("match_before_trash", "return_line_id")
                            .to("return_line", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("match_before_trash", "purchase_line_id")
                            .to("purchase_line", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("match_before_trash", "matched_by_person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("match_before_trash").to_owned())
            .await?;
        for table in ["return", "purchase"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(table)
                        .drop_column("deleted_at")
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
