use sea_orm_migration::{prelude::*, schema::*};

pub struct ConnectExtensions;

impl MigrationName for ConnectExtensions {
    fn name(&self) -> &str {
        "m20261222_000020_connect_extensions"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for ConnectExtensions {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("extension_connection")
                    .col(pk_auto("id"))
                    .col(integer("person_id"))
                    .col(string("name"))
                    // The connection code itself is never stored.
                    .col(string_uniq("code_hash"))
                    .col(timestamp_with_time_zone("connected_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("extension_connection", "person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("extension_connection").to_owned())
            .await
    }
}
