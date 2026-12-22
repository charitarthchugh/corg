use sea_orm_migration::{prelude::*, schema::*};

pub struct AttachDocumentsToPurchases;

impl MigrationName for AttachDocumentsToPurchases {
    fn name(&self) -> &str {
        "m20261221_000009_attach_documents_to_purchases"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for AttachDocumentsToPurchases {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // The file itself is in the document folder, under `stored_as`. A
        // document outlives the sign-in of the person who attached it.
        manager
            .create_table(
                Table::create()
                    .table("document")
                    .col(pk_auto("id"))
                    .col(integer("purchase_id"))
                    .col(string("name"))
                    .col(string("media_type"))
                    .col(big_integer("size_bytes"))
                    .col(string_uniq("stored_as"))
                    .col(integer_null("added_by_person_id"))
                    .col(timestamp_with_time_zone("added_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("document", "purchase_id")
                            .to("purchase", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from("document", "added_by_person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("document").to_owned())
            .await
    }
}
