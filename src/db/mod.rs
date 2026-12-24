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

use std::{
    fs::{self, File},
    io,
    path::Path,
};

use chrono::Utc;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, DbErr,
};
use sea_orm_migration::MigratorTrait;

/// The folder of the copies of a SQLite database, in the data folder.
const DATABASE_COPIES: &str = "database-copies";

/// How many copies of a SQLite database are kept.
const COPIES_KEPT: usize = 3;

/// Why Corg has no database to work with.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error(transparent)]
    Database(#[from] DbErr),
    #[error(
        "Corg did not start, because it could not copy the database before a migration: {0}. The database is as it was."
    )]
    Copy(String),
}

/// Connects to the database at `url` and brings its tables up to date.
///
/// A SQLite database that an older Corg made is first copied into
/// `data_dir`, and no migration runs unless the copy was made (ADR 0007).
pub async fn connect(url: &str, data_dir: &Path) -> Result<DatabaseConnection, ConnectError> {
    let mut options = ConnectOptions::new(url);
    options.sqlx_logging(false);
    let db = Database::connect(options).await?;
    let to_run = migration::Migrator::get_pending_migrations(&db).await?;
    if to_run.is_empty() {
        return Ok(db);
    }
    // A database that no migration ran on yet is new: it holds nothing.
    let holds_records = !migration::Migrator::get_applied_migrations(&db)
        .await?
        .is_empty();
    if holds_records {
        // One of the exceptions that ADR 0003 lists: Corg can copy a
        // SQLite database itself, and cannot copy a Postgres database.
        if db.get_database_backend() == DatabaseBackend::Sqlite {
            let copy = copy_sqlite(&db, &data_dir.join(DATABASE_COPIES))
                .await
                .map_err(ConnectError::Copy)?;
            tracing::info!("Corg copied the database to {copy} before a migration.");
        } else {
            tracing::warn!(
                "Corg does not copy a Postgres database before a migration. If this migration fails, restore the dump that you made before the upgrade."
            );
        }
    }
    tracing::info!(
        "Corg now runs {} on the database: {}.",
        if to_run.len() == 1 {
            "1 migration".to_owned()
        } else {
            format!("{} migrations", to_run.len())
        },
        to_run
            .iter()
            .map(|migration| migration.name())
            .collect::<Vec<_>>()
            .join(", ")
    );
    migration::Migrator::up(&db, None).await?;
    Ok(db)
}

/// Copies a SQLite database into `copies` as it is at this moment, flushes
/// the copy to disk, and then removes all but the newest copies. Gives the
/// path of the copy.
async fn copy_sqlite(db: &DatabaseConnection, copies: &Path) -> Result<String, String> {
    let said = |error: io::Error| format!("{}: {error}", copies.display());
    fs::create_dir_all(copies).map_err(said)?;
    // The names sort by the time of the copy.
    let name = format!("corg-{}.db", Utc::now().format("%Y%m%dT%H%M%S%.6fZ"));
    let copy = copies.join(&name);
    let part = copies.join(format!("{name}.part"));
    let _ = fs::remove_file(&part);
    let target = part
        .to_str()
        .ok_or_else(|| format!("{} is not a name SQLite can take", part.display()))?;
    // SQLite writes a whole, consistent copy, also of what it has not yet
    // moved into the database file.
    db.execute_unprepared(&format!("VACUUM INTO '{}'", target.replace('\'', "''")))
        .await
        .map_err(|error| format!("{}: {error}", part.display()))?;
    let flushed = File::open(&part)
        .and_then(|file| file.sync_all())
        .and_then(|()| fs::rename(&part, &copy))
        .and_then(|()| File::open(copies)?.sync_all());
    if let Err(error) = flushed {
        let _ = fs::remove_file(&part);
        return Err(said(error));
    }

    let mut older: Vec<_> = fs::read_dir(copies)
        .map_err(said)?
        .filter_map(Result::ok)
        .filter(|file| {
            let name = file.file_name();
            let name = name.to_string_lossy();
            name.starts_with("corg-") && name.ends_with(".db")
        })
        .map(|file| file.path())
        .collect();
    older.sort();
    older.truncate(older.len().saturating_sub(COPIES_KEPT));
    for old in older {
        if let Err(error) = fs::remove_file(&old) {
            tracing::warn!(
                "could not remove the old copy {} of the database: {error}",
                old.display()
            );
        }
    }
    Ok(copy.display().to_string())
}
