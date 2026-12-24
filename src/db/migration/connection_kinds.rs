use sea_orm_migration::{prelude::*, schema::*};

pub struct GiveConnectionsAKind;

impl MigrationName for GiveConnectionsAKind {
    fn name(&self) -> &str {
        "m20261224_000026_give_connections_a_kind"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for GiveConnectionsAKind {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("extension_connection")
                    // Every connection so far is of the browser extension.
                    .add_column(string("kind").default("extension"))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("extension_connection")
                    .drop_column("kind")
                    .to_owned(),
            )
            .await
    }
}
