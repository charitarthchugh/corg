pub mod cardholder;
pub mod category;
pub mod document;
pub mod extension_connection;
pub mod installation;
pub mod match_before_trash;
pub mod membership;
mod migration;
pub mod person;
pub mod price_adjustment;
pub mod product;
pub mod purchase;
pub mod purchase_line;
pub mod return_line;
pub mod returns;
pub mod session;

use sea_orm::{ConnectOptions, Database, DatabaseConnection, DbErr};
use sea_orm_migration::MigratorTrait;

/// Connects to the database at `url` and brings its tables up to date.
pub async fn connect(url: &str) -> Result<DatabaseConnection, DbErr> {
    let mut options = ConnectOptions::new(url);
    options.sqlx_logging(false);
    let db = Database::connect(options).await?;
    migration::Migrator::up(&db, None).await?;
    Ok(db)
}
