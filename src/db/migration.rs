mod cardholders;
mod connection_kinds;
mod discounts;
mod extension_connections;
mod import_returns;
mod imports;
mod online_orders;
mod price_adjustments;
mod product_categories;
mod purchase_documents;
mod read_from_documents;
mod return_documents;
mod returns;
mod trash;
mod warehouse_purchases;

use sea_orm_migration::{prelude::*, schema::*};

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(CreateInstallationAndPeople),
            Box::new(AddHouseholdName),
            Box::new(warehouse_purchases::RecordWarehousePurchases),
            Box::new(product_categories::CategoriseProducts),
            Box::new(online_orders::RecordOnlineOrders),
            Box::new(discounts::RecordDiscounts),
            Box::new(price_adjustments::RecordPriceAdjustments),
            Box::new(purchase_documents::AttachDocumentsToPurchases),
            Box::new(imports::ImportPurchases),
            Box::new(returns::RecordReturns),
            Box::new(return_documents::AttachDocumentsToReturns),
            Box::new(import_returns::ImportReturns),
            Box::new(trash::MoveToTrash),
            Box::new(extension_connections::ConnectExtensions),
            Box::new(cardholders::PutPeopleOnMemberships),
            Box::new(read_from_documents::RememberDocumentsReadFrom),
            Box::new(connection_kinds::GiveConnectionsAKind),
        ]
    }
}

struct CreateInstallationAndPeople;

impl MigrationName for CreateInstallationAndPeople {
    fn name(&self) -> &str {
        "m20261221_000001_create_installation_and_people"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for CreateInstallationAndPeople {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("installation")
                    .col(integer("id").primary_key())
                    .col(timestamp_with_time_zone("set_up_at"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table("person")
                    .col(pk_auto("id"))
                    .col(string_uniq("name"))
                    .col(string("password_hash"))
                    .col(string("role"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table("session")
                    .col(string("token_hash").primary_key())
                    .col(integer("person_id"))
                    .col(timestamp_with_time_zone("expires_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .from("session", "person_id")
                            .to("person", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in ["session", "person", "installation"] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        Ok(())
    }
}

struct AddHouseholdName;

impl MigrationName for AddHouseholdName {
    fn name(&self) -> &str {
        "m20261221_000002_add_household_name"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for AddHouseholdName {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("installation")
                    .add_column(string("household_name").default(""))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("installation")
                    .drop_column("household_name")
                    .to_owned(),
            )
            .await
    }
}
