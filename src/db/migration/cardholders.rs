use sea_orm_migration::{prelude::*, schema::*};

pub struct PutPeopleOnMemberships;

impl MigrationName for PutPeopleOnMemberships {
    fn name(&self) -> &str {
        "m20261223_000023_put_people_on_memberships"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for PutPeopleOnMemberships {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // A person is on a membership once at most. That a membership has
        // at most two Cardholders is a rule of the application.
        manager
            .create_table(
                Table::create()
                    .table("cardholder")
                    .col(integer("membership_id"))
                    .col(integer("person_id"))
                    .primary_key(Index::create().col("membership_id").col("person_id"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("cardholder", "membership_id")
                            .to("membership", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("cardholder", "person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("cardholder").to_owned())
            .await
    }
}
