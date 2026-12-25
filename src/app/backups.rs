//! Backups: one file with all records and documents, in a format that does
//! not depend on the database, and restoring it into a new installation.
//!
//! A backup is a ZIP archive. Its `backup.json` holds the format version,
//! when the backup was made and every record, table by table. The file of
//! each document is beside it as `documents/<stored_as>`.
//!
//! Sessions are left out, so everyone signs in again after a restore, while
//! a connected browser extension stays connected. The
//! photo-reading models are left out too: they can be downloaded again.

use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use sea_orm::{
    AccessMode, ActiveModelTrait, ConnectionTrait, DatabaseBackend, DatabaseTransaction, DbErr,
    EntityTrait, IntoActiveModel, IsolationLevel, SqlErr, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};

use super::{Corg, Error, documents::MAX_DOCUMENT_BYTES, owner_only};
use crate::{
    db::{
        cardholder, category, document, extension_connection, installation, match_before_trash,
        membership, person, price_adjustment, product, purchase, purchase_line, return_line,
        returns,
    },
    photo_models,
};

/// The version of the format that this Corg writes, and the only one it
/// restores. Raise it whenever a record gains, loses or changes a field,
/// and teach [`unpack`] to read the older versions.
pub const FORMAT_VERSION: u32 = 1;

/// The name of the records inside a backup.
const RECORDS: &str = "backup.json";

/// The largest backup an installation restores unless it is told
/// otherwise, in bytes: 4 GB. Restoring is open to anyone who reaches a new
/// installation, so what it takes in has an end.
pub const MAX_RESTORE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Records are small, and they are read into memory. More than this is not
/// a backup Corg made.
const MAX_RECORDS_BYTES: u64 = 128 * 1024 * 1024;

/// How often a backup is started again because a document was removed
/// while its file was being copied.
const ATTEMPTS: usize = 3;

/// A backup that was just made, ready to be sent.
pub struct Backup {
    /// The archive, positioned at its start. It has no name in any folder,
    /// so it is gone once it is closed.
    pub file: File,
    pub size_bytes: u64,
    pub created_at: DateTime<Utc>,
}

/// What the Owner should know after a restore.
#[derive(Debug, Serialize)]
pub struct Restored {
    /// When the backup was made.
    pub backup_created_at: DateTime<Utc>,
    /// Whether this installation can read photos. The models are never
    /// part of a backup.
    pub photo_models_installed: bool,
}

/// What `backup.json` holds.
#[derive(Serialize, Deserialize)]
struct Contents {
    format_version: u32,
    created_at: DateTime<Utc>,
    records: Records,
}

/// Only what is needed to tell whether the rest can be read.
#[derive(Deserialize)]
struct Header {
    format_version: u64,
}

/// Every record of the installation, under the name of its table. A new
/// table belongs here, in [`Records::read`] and in [`Records::insert`]: a
/// test fails while a table is in neither this list nor its list of what
/// a backup leaves out.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Records {
    installation: Vec<installation::Model>,
    person: Vec<person::Model>,
    extension_connection: Vec<extension_connection::Model>,
    membership: Vec<membership::Model>,
    /// Absent from a backup made before memberships had Cardholders.
    #[serde(default)]
    cardholder: Vec<cardholder::Model>,
    category: Vec<category::Model>,
    product: Vec<product::Model>,
    purchase: Vec<purchase::Model>,
    purchase_line: Vec<purchase_line::Model>,
    price_adjustment: Vec<price_adjustment::Model>,
    #[serde(rename = "return")]
    returns: Vec<returns::Model>,
    return_line: Vec<return_line::Model>,
    document: Vec<document::Model>,
    match_before_trash: Vec<match_before_trash::Model>,
}

/// The tables whose ids the database hands out. A Cardholder has none of
/// its own.
const TABLES_WITH_OWN_IDS: [&str; 12] = [
    "person",
    "extension_connection",
    "membership",
    "category",
    "product",
    "purchase",
    "purchase_line",
    "price_adjustment",
    "return",
    "return_line",
    "document",
    "match_before_trash",
];

impl Records {
    /// Everything as it is at the one moment `db` sees.
    async fn read(db: &DatabaseTransaction) -> Result<Self, DbErr> {
        Ok(Self {
            installation: installation::Entity::find().all(db).await?,
            person: person::Entity::find().all(db).await?,
            extension_connection: extension_connection::Entity::find().all(db).await?,
            membership: membership::Entity::find().all(db).await?,
            cardholder: cardholder::Entity::find().all(db).await?,
            category: category::Entity::find().all(db).await?,
            product: product::Entity::find().all(db).await?,
            purchase: purchase::Entity::find().all(db).await?,
            purchase_line: purchase_line::Entity::find().all(db).await?,
            price_adjustment: price_adjustment::Entity::find().all(db).await?,
            returns: returns::Entity::find().all(db).await?,
            return_line: return_line::Entity::find().all(db).await?,
            document: document::Entity::find().all(db).await?,
            match_before_trash: match_before_trash::Entity::find().all(db).await?,
        })
    }

    /// Saves everything but the installation itself, each record after
    /// the records it refers to.
    async fn insert(self, db: &DatabaseTransaction) -> Result<(), DbErr> {
        insert_all(db, self.person).await?;
        insert_all(db, self.extension_connection).await?;
        insert_all(db, self.membership).await?;
        insert_all(db, self.cardholder).await?;
        insert_all(db, self.category).await?;
        insert_all(db, self.product).await?;
        insert_all(db, self.purchase).await?;
        insert_all(db, self.purchase_line).await?;
        insert_all(db, self.price_adjustment).await?;
        insert_all(db, self.returns).await?;
        insert_all(db, self.return_line).await?;
        insert_all(db, self.document).await?;
        insert_all(db, self.match_before_trash).await?;
        if db.get_database_backend() == DatabaseBackend::Postgres {
            // Postgres does not notice ids it did not hand out itself. One
            // of the exceptions that ADR 0003 lists: SQLite needs nothing.
            for table in TABLES_WITH_OWN_IDS {
                db.execute_unprepared(&format!(
                    "SELECT setval(pg_get_serial_sequence('\"{table}\"', 'id'), \
                     COALESCE((SELECT MAX(id) FROM \"{table}\"), 0) + 1, false)"
                ))
                .await?;
            }
        }
        Ok(())
    }
}

async fn insert_all<M, A>(db: &DatabaseTransaction, records: Vec<M>) -> Result<(), DbErr>
where
    M: IntoActiveModel<A>,
    A: ActiveModelTrait + Send,
{
    let mut records = records.into_iter().peekable();
    while records.peek().is_some() {
        // Few enough at a time for the number of values a statement can carry.
        let some = records.by_ref().take(200);
        A::Entity::insert_many(some.map(IntoActiveModel::into_active_model))
            .exec_without_returning(db)
            .await?;
    }
    Ok(())
}

impl Corg {
    /// Makes a backup of all records and documents as they are at one moment.
    pub async fn create_backup(&self, actor: &person::Model) -> Result<Backup, Error> {
        owner_only(actor)?;
        let mut attempt = 1;
        loop {
            let created_at = self.clock.now();
            let contents = Contents {
                format_version: FORMAT_VERSION,
                created_at,
                records: self.records_at_one_moment().await?,
            };
            let documents = self.documents.clone();
            let archive = self.backup_workfile()?;
            let packed =
                tokio::task::spawn_blocking(move || pack(&contents, &documents, archive)).await?;
            match packed {
                Ok(mut file) => {
                    let size_bytes = file.metadata()?.len();
                    file.rewind()?;
                    return Ok(Backup {
                        file,
                        size_bytes,
                        created_at,
                    });
                }
                // A document was removed after its record was read. The
                // next attempt reads the records without it.
                Err(error) if error.kind() == ErrorKind::NotFound && attempt < ATTEMPTS => {
                    attempt += 1;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    async fn records_at_one_moment(&self) -> Result<Records, Error> {
        let transaction = match self.db.get_database_backend() {
            // Without this, each query of a Postgres transaction sees what
            // was committed just before it. One of the exceptions that ADR
            // 0003 lists.
            DatabaseBackend::Postgres => {
                self.db
                    .begin_with_config(
                        Some(IsolationLevel::RepeatableRead),
                        Some(AccessMode::ReadOnly),
                    )
                    .await?
            }
            // A SQLite transaction reads from one moment already.
            _ => self.db.begin().await?,
        };
        let records = Records::read(&transaction).await?;
        transaction.commit().await?;
        Ok(records)
    }

    /// An empty file in the data folder to build or receive a backup in.
    /// It has no name, so it is gone once it is closed.
    pub fn backup_workfile(&self) -> Result<File, Error> {
        fs::create_dir_all(&*self.documents)?;
        let name = format!("backup-{}.part", hex::encode(rand::random::<[u8; 16]>()));
        let path = self.documents.join(name);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        fs::remove_file(&path)?;
        Ok(file)
    }

    /// Whether a backup can be restored here: only while the installation
    /// is new and empty.
    pub async fn check_restorable(&self) -> Result<(), Error> {
        if self.needs_setup().await? {
            Ok(())
        } else {
            Err(Error::RestoreOverData)
        }
    }

    /// Refuses a backup of more bytes than this installation restores. An
    /// upload is checked as it arrives, so that no more is taken in.
    pub fn check_backup_size(&self, bytes: u64) -> Result<(), Error> {
        if bytes > self.max_restore_bytes {
            return Err(Error::BackupTooLarge {
                max_bytes: self.max_restore_bytes,
            });
        }
        Ok(())
    }

    /// Restores the backup in `archive` into this new, empty installation:
    /// all of it, or nothing.
    pub async fn restore_backup(&self, archive: File) -> Result<Restored, Error> {
        self.check_restorable().await?;
        self.check_backup_size(archive.metadata()?.len())?;
        let documents = self.documents.clone();
        let max_bytes = self.max_restore_bytes;
        let (contents, unpacked) =
            tokio::task::spawn_blocking(move || unpack(archive, &documents, max_bytes)).await??;
        let Contents {
            created_at,
            mut records,
            ..
        } = contents;

        let installation = match records.installation.pop() {
            Some(installation)
                if records.installation.is_empty() && installation.id == installation::ONLY_ID =>
            {
                installation
            }
            _ => return Err(damaged("it does not hold one installation")),
        };
        let transaction = self.db.begin().await?;
        // As in setup: of several people restoring or setting up at the
        // same moment, the primary key lets one succeed.
        installation::Entity::insert(installation.into_active_model())
            .exec_without_returning(&transaction)
            .await
            .map_err(|error| match error.sql_err() {
                Some(SqlErr::UniqueConstraintViolation(_)) => Error::RestoreOverData,
                _ => Error::Database(error),
            })?;
        if let Err(error) = records.insert(&transaction).await {
            // The archive was whole, yet the database refuses its records:
            // they do not refer to each other as Corg's records do.
            tracing::warn!("could not restore the records of a backup: {error}");
            return Err(damaged("its records do not fit together"));
        }
        transaction.commit().await?;
        unpacked.keep();

        Ok(Restored {
            backup_created_at: created_at,
            photo_models_installed: self.photo_models.status().state
                == photo_models::State::Installed,
        })
    }
}

fn damaged(what: &'static str) -> Error {
    Error::DamagedBackup(what)
}

fn entry_name(document: &document::Model) -> String {
    format!("documents/{}", document.stored_as)
}

/// Writes the archive: the records, then the file of each document.
fn pack(contents: &Contents, documents: &Path, archive: File) -> io::Result<File> {
    let mut archive = ZipWriter::new(archive);
    let squeezed = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    archive.start_file(RECORDS, squeezed).map_err(io_error)?;
    serde_json::to_writer(&mut archive, contents)?;
    // PDFs and photos do not get smaller.
    let as_it_is = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);
    for document in &contents.records.document {
        let mut file = File::open(documents.join(&document.stored_as))?;
        archive
            .start_file(entry_name(document), as_it_is)
            .map_err(io_error)?;
        io::copy(&mut file, &mut archive)?;
    }
    let mut archive = archive.finish().map_err(io_error)?;
    archive.flush()?;
    Ok(archive)
}

fn io_error(error: ZipError) -> io::Error {
    match error {
        ZipError::Io(error) => error,
        error => io::Error::other(error),
    }
}

/// The files of documents that a restore has put in the document folder.
/// They are removed again unless the restore gets to [`Unpacked::keep`]:
/// until then they are copies of what is in the backup, and no record of
/// this installation has them as its documents.
struct Unpacked {
    files: Vec<PathBuf>,
}

impl Unpacked {
    fn keep(mut self) {
        self.files.clear();
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
    }
}

/// Reads the records out of the archive and puts the file of each document
/// in the document folder, after checking that the backup is one this Corg
/// can restore and that all of it is there.
///
/// An archive can say one size and unpack into another, so nothing is
/// trusted to be as small as it says: the records are read up to their
/// limit, each document up to the size its record gives, and the documents
/// together up to `max_bytes`, the most this installation restores.
fn unpack(archive: File, documents: &Path, max_bytes: u64) -> Result<(Contents, Unpacked), Error> {
    let mut archive = ZipArchive::new(archive).map_err(|_| damaged("it is not a whole archive"))?;
    let max_records_bytes = MAX_RECORDS_BYTES.min(max_bytes);
    let mut records = Vec::new();
    archive
        .by_name(RECORDS)
        .map_err(|_| damaged("it has no records"))?
        .take(max_records_bytes + 1)
        .read_to_end(&mut records)
        .map_err(|_| damaged("its records cannot be read"))?;
    if records.len() as u64 > max_records_bytes {
        return Err(damaged(
            "its records are larger than the records of a backup can be",
        ));
    }
    let header: Header =
        serde_json::from_slice(&records).map_err(|_| damaged("its records cannot be read"))?;
    if header.format_version != u64::from(FORMAT_VERSION) {
        return Err(Error::UnsupportedBackup {
            format_version: header.format_version,
        });
    }
    let contents: Contents =
        serde_json::from_slice(&records).map_err(|_| damaged("its records are not complete"))?;

    // What the documents come to is known before any of them is unpacked.
    let mut all_documents: u64 = 0;
    for document in &contents.records.document {
        let size = u64::try_from(document.size_bytes)
            .map_err(|_| damaged("the file of a document is not whole"))?;
        if size > MAX_DOCUMENT_BYTES as u64 {
            return Err(damaged("a document is larger than a document can be"));
        }
        all_documents = all_documents.saturating_add(size);
    }
    if all_documents > max_bytes {
        return Err(Error::BackupTooLarge { max_bytes });
    }

    let mut unpacked = Unpacked { files: Vec::new() };
    let mut names = HashSet::new();
    for document in &contents.records.document {
        // The name becomes a path, so it must be one Corg could have made.
        let name = &document.stored_as;
        let made_by_corg = name.len() == 32
            && name
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if !made_by_corg || !names.insert(name) {
            return Err(damaged("a document has a name Corg did not give it"));
        }
        let entry = archive
            .by_name(&entry_name(document))
            .map_err(|_| damaged("the file of a document is missing"))?;
        let size = u64::try_from(document.size_bytes).unwrap_or_default();
        if size != entry.size() {
            return Err(damaged("the file of a document is not whole"));
        }
        fs::create_dir_all(documents)?;
        let path = documents.join(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        unpacked.files.push(path);
        // The archive gave the size, and may unpack into more: one byte
        // past it is enough to know. Reading to the end also checks the
        // file against its checksum.
        let mut entry = entry.take(size + 1);
        let mut piece = vec![0; 64 * 1024];
        let mut written: u64 = 0;
        loop {
            match entry.read(&mut piece) {
                Ok(0) => break,
                Ok(read) => {
                    written += read as u64;
                    if written > size {
                        return Err(damaged("the file of a document is not whole"));
                    }
                    file.write_all(&piece[..read])?;
                }
                Err(_) => return Err(damaged("the file of a document is damaged")),
            }
        }
        if written != size {
            return Err(damaged("the file of a document is not whole"));
        }
        file.sync_all()?;
    }
    if !unpacked.files.is_empty() {
        // The names are on disk once the folder is.
        File::open(documents)?.sync_all()?;
    }
    Ok((contents, unpacked))
}
