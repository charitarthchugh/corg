use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::PoisonError,
};

use sea_orm::{ActiveValue::Set, ConnectionTrait, QueryOrder, prelude::*};
use serde::Serialize;
use tokio::fs;

use super::{Corg, Error, owner_only};
use crate::db::{
    document::{self, MediaType},
    person, purchase, returns,
};

/// The largest file that can be a document, in megabytes.
pub const MAX_DOCUMENT_MEGABYTES: usize = 20;

/// The largest file that can be a document.
pub const MAX_DOCUMENT_BYTES: usize = MAX_DOCUMENT_MEGABYTES * 1024 * 1024;

/// The longest name a document keeps, in characters.
const MAX_NAME_LENGTH: usize = 200;

/// A document as people see it. Its file is read separately.
#[derive(Serialize)]
pub struct Document {
    pub id: i32,
    /// The purchase the document is evidence of, unless it is of a return.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_id: Option<i32>,
    /// The return the document is evidence of, unless it is of a purchase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_id: Option<i32>,
    /// What the file was called when it was attached.
    pub name: String,
    pub media_type: MediaType,
    pub size_bytes: i64,
    /// Empty once the person who attached the document has lost access.
    pub added_by: Option<String>,
    /// Whether its purchase or return was read from it.
    #[serde(skip)]
    pub read_from: bool,
}

impl Document {
    /// Whether a person can remove the document. The one that its
    /// purchase or return was read from stays for as long as that
    /// purchase or return exists (ADR 0007).
    pub fn can_be_removed(&self) -> bool {
        !self.read_from
    }
}

/// A document with the contents of its file, exactly as they were attached.
pub struct DocumentFile {
    pub document: Document,
    pub contents: Vec<u8>,
}

/// Where the files in the document folder and the documents differ, as
/// Corg found when it started.
#[derive(Clone, Default, Serialize)]
pub struct DocumentsCheck {
    /// The documents that have no file, in the order they were attached.
    pub documents_without_file: Vec<DocumentWithoutFile>,
    /// The names of the files that no document has, in the order of the
    /// names.
    pub files_without_document: Vec<String>,
}

/// A document whose file is not in the document folder.
#[derive(Clone, Serialize)]
pub struct DocumentWithoutFile {
    pub id: i32,
    /// What the file was called when it was attached.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_id: Option<i32>,
    /// The name its file has in the document folder.
    pub stored_as: String,
    /// Whether its purchase or return is in Trash.
    pub in_trash: bool,
}

impl MediaType {
    /// How the name of a file of this kind ends.
    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Html => "html",
        }
    }

    /// What a file is, judged by how its contents begin. Its name plays no part.
    fn of(contents: &[u8]) -> Option<Self> {
        if contents.starts_with(b"%PDF-") {
            Some(Self::Pdf)
        } else if contents.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if contents.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else {
            None
        }
    }
}

/// The name to keep for a file: the last part of a path, without characters
/// that cannot be shown.
fn tidy_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_NAME_LENGTH)
        .collect();
    match name.trim() {
        "" => "document".to_owned(),
        name => name.to_owned(),
    }
}

/// What a document is evidence of.
#[derive(Clone, Copy)]
pub(super) enum EvidenceOf {
    Purchase(i32),
    Return(i32),
}

impl EvidenceOf {
    fn purchase_id(self) -> Option<i32> {
        match self {
            Self::Purchase(id) => Some(id),
            Self::Return(_) => None,
        }
    }

    fn return_id(self) -> Option<i32> {
        match self {
            Self::Purchase(_) => None,
            Self::Return(id) => Some(id),
        }
    }

    /// The documents of this purchase or return.
    fn documents(self) -> Select<document::Entity> {
        document::Entity::find().filter(match self {
            Self::Purchase(id) => document::Column::PurchaseId.eq(id),
            Self::Return(id) => document::Column::ReturnId.eq(id),
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Purchase(_) => "purchase",
            Self::Return(_) => "return",
        }
    }

    /// The document this purchase or return was read from, if it
    /// remembers one.
    async fn read_from(self, db: &impl ConnectionTrait) -> Result<Option<i32>, DbErr> {
        Ok(match self {
            Self::Purchase(id) => purchase::Entity::find_by_id(id)
                .one(db)
                .await?
                .and_then(|purchase| purchase.read_from_document_id),
            Self::Return(id) => returns::Entity::find_by_id(id)
                .one(db)
                .await?
                .and_then(|a_return| a_return.read_from_document_id),
        })
    }

    /// Remembers the document this purchase or return was read from. For
    /// an Online Order that is imported again, the newest takes its place.
    async fn remember_read_from(
        self,
        db: &impl ConnectionTrait,
        document: i32,
    ) -> Result<(), DbErr> {
        match self {
            Self::Purchase(id) => {
                purchase::Entity::update_many()
                    .col_expr(purchase::Column::ReadFromDocumentId, Expr::value(document))
                    .filter(purchase::Column::Id.eq(id))
                    .exec(db)
                    .await?;
            }
            Self::Return(id) => {
                returns::Entity::update_many()
                    .col_expr(returns::Column::ReadFromDocumentId, Expr::value(document))
                    .filter(returns::Column::Id.eq(id))
                    .exec(db)
                    .await?;
            }
        }
        Ok(())
    }

    async fn require(self, db: &impl ConnectionTrait) -> Result<(), Error> {
        let (found, what) = match self {
            Self::Purchase(id) => (
                purchase::Entity::find_by_id(id)
                    .filter(purchase::Column::DeletedAt.is_null())
                    .one(db)
                    .await?
                    .is_some(),
                "purchase",
            ),
            Self::Return(id) => (
                returns::Entity::find_by_id(id)
                    .filter(returns::Column::DeletedAt.is_null())
                    .one(db)
                    .await?
                    .is_some(),
                "return",
            ),
        };
        if found {
            Ok(())
        } else {
            Err(Error::NotFound(what))
        }
    }
}

impl Corg {
    /// Attaches a file to a purchase as a document.
    pub async fn attach_document(
        &self,
        added_by: &person::Model,
        purchase_id: i32,
        name: &str,
        contents: Vec<u8>,
    ) -> Result<Document, Error> {
        let evidence_of = EvidenceOf::Purchase(purchase_id);
        self.attach(added_by, evidence_of, name, contents).await
    }

    /// Attaches a file to a return as a document.
    pub async fn attach_document_to_return(
        &self,
        added_by: &person::Model,
        return_id: i32,
        name: &str,
        contents: Vec<u8>,
    ) -> Result<Document, Error> {
        let evidence_of = EvidenceOf::Return(return_id);
        self.attach(added_by, evidence_of, name, contents).await
    }

    /// The documents attached to a purchase, in the order they were attached.
    pub async fn purchase_documents(&self, purchase_id: i32) -> Result<Vec<Document>, Error> {
        self.documents_of(EvidenceOf::Purchase(purchase_id)).await
    }

    /// The documents attached to a return, in the order they were attached.
    pub async fn return_documents(&self, return_id: i32) -> Result<Vec<Document>, Error> {
        self.documents_of(EvidenceOf::Return(return_id)).await
    }

    async fn attach(
        &self,
        added_by: &person::Model,
        evidence_of: EvidenceOf,
        name: &str,
        contents: Vec<u8>,
    ) -> Result<Document, Error> {
        evidence_of.require(&self.db).await?;
        if contents.is_empty() {
            return Err(Error::Invalid("Select a file to attach.".to_owned()));
        }
        if contents.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::DocumentTooLarge);
        }
        let media_type = MediaType::of(&contents).ok_or(Error::UnsupportedDocument)?;
        let document = self
            .store_document(&self.db, added_by, evidence_of, name, media_type, contents)
            .await?;
        let read_from = evidence_of.read_from(&self.db).await?;
        Ok(described(document, Some(added_by.name.clone()), read_from))
    }

    /// Keeps a file as a document of a purchase or return: the file in the document
    /// folder, flushed to disk, and then its record in `db`. If `db` is
    /// a transaction that is then abandoned, the caller moves the file to
    /// the holding folder with [`Self::set_aside_document_file`].
    pub(super) async fn store_document(
        &self,
        db: &impl ConnectionTrait,
        added_by: &person::Model,
        evidence_of: EvidenceOf,
        name: &str,
        media_type: MediaType,
        contents: Vec<u8>,
    ) -> Result<document::Model, Error> {
        let stored_as = hex::encode(rand::random::<[u8; 16]>());
        let size_bytes = contents.len() as i64;
        let folder = self.documents.clone();
        let file = stored_as.clone();
        let written =
            tokio::task::spawn_blocking(move || write_whole(&folder, &file, &contents)).await?;
        if let Err(error) = written {
            // The file can be there whole while its name is not yet on disk.
            self.set_aside(&stored_as, media_type).await;
            return Err(error.into());
        }
        let document = document::ActiveModel {
            purchase_id: Set(evidence_of.purchase_id()),
            return_id: Set(evidence_of.return_id()),
            name: Set(tidy_name(name)),
            media_type: Set(media_type),
            size_bytes: Set(size_bytes),
            stored_as: Set(stored_as.clone()),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            ..Default::default()
        }
        .insert(db)
        .await;
        match document {
            Ok(document) => Ok(document),
            Err(error) => {
                self.set_aside(&stored_as, media_type).await;
                Err(error.into())
            }
        }
    }

    /// Keeps the upload of an import as the document that its purchase or
    /// return was read from, as [`Self::store_document`] keeps a file.
    pub(super) async fn store_document_read_from(
        &self,
        db: &impl ConnectionTrait,
        added_by: &person::Model,
        evidence_of: EvidenceOf,
        name: &str,
        media_type: MediaType,
        contents: Vec<u8>,
    ) -> Result<document::Model, Error> {
        let document = self
            .store_document(db, added_by, evidence_of, name, media_type, contents)
            .await?;
        if let Err(error) = evidence_of.remember_read_from(db, document.id).await {
            self.set_aside_document_file(&document).await;
            return Err(error.into());
        }
        Ok(document)
    }

    /// Moves to the holding folder the file of a document whose record was
    /// never kept.
    pub(super) async fn set_aside_document_file(&self, document: &document::Model) {
        self.set_aside(&document.stored_as, document.media_type)
            .await;
    }

    /// Moves the files of documents whose records are gone to the holding
    /// folder. Corg never deletes the file of a document (ADR 0007).
    pub(super) async fn set_aside_document_files(&self, documents: &[document::Model]) {
        for document in documents {
            self.set_aside_document_file(document).await;
        }
    }

    /// Moves a file from the document folder to the holding folder. The
    /// records no longer need the file, so a failure is logged and the file
    /// stays where it is: Corg reports it when it starts.
    async fn set_aside(&self, stored_as: &str, media_type: MediaType) {
        let from = self.documents.join(stored_as);
        let holding = self.removed_documents.clone();
        let to = holding.join(format!("{stored_as}.{}", media_type.extension()));
        let documents = self.documents.clone();
        let moved = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&holding)?;
            std::fs::rename(&from, &to)?;
            File::open(&holding)?.sync_all()?;
            File::open(&documents)?.sync_all()
        })
        .await
        .unwrap_or_else(|error| Err(io::Error::other(error)));
        match moved {
            Err(error) if error.kind() != ErrorKind::NotFound => tracing::error!(
                "could not move the file {stored_as} of a removed document to the holding folder: {error}"
            ),
            _ => {}
        }
    }

    /// Looks for each document whose file is missing and each file in the
    /// document folder that no document has, logs them and remembers them
    /// for the Owner. Corg does this when it starts. It repairs and
    /// deletes nothing (ADR 0007).
    pub async fn check_documents(&self) -> Result<(), Error> {
        let folder = self.documents.clone();
        let mut files = tokio::task::spawn_blocking(move || file_names(&folder)).await??;
        let documents = document::Entity::find()
            .order_by_asc(document::Column::Id)
            .all(&self.db)
            .await?;
        let mut found = DocumentsCheck::default();
        for document in documents {
            if files.remove(&document.stored_as) {
                continue;
            }
            let evidence_of = match (document.purchase_id, document.return_id) {
                (Some(purchase), _) => Some(EvidenceOf::Purchase(purchase)),
                (None, Some(a_return)) => Some(EvidenceOf::Return(a_return)),
                (None, None) => None,
            };
            let in_trash = match evidence_of {
                Some(evidence_of) => evidence_of.require(&self.db).await.is_err(),
                None => false,
            };
            tracing::warn!(
                "the document {} ({}) has no file: {} is not in the document folder",
                document.id,
                document.name,
                document.stored_as
            );
            found.documents_without_file.push(DocumentWithoutFile {
                id: document.id,
                name: document.name,
                purchase_id: document.purchase_id,
                return_id: document.return_id,
                stored_as: document.stored_as,
                in_trash,
            });
        }
        for file in &files {
            tracing::warn!("the file {file} in the document folder belongs to no document");
        }
        found.files_without_document = files.into_iter().collect();
        *self
            .documents_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = found;
        Ok(())
    }

    /// What [`Self::check_documents`] found when Corg started.
    pub fn documents_check(&self, actor: &person::Model) -> Result<DocumentsCheck, Error> {
        owner_only(actor)?;
        Ok(self
            .documents_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    async fn documents_of(&self, evidence_of: EvidenceOf) -> Result<Vec<Document>, Error> {
        evidence_of.require(&self.db).await?;
        let documents = evidence_of
            .documents()
            .order_by_asc(document::Column::Id)
            .all(&self.db)
            .await?;
        let people = documents
            .iter()
            .filter_map(|document| document.added_by_person_id);
        let people: HashMap<i32, String> = person::Entity::find()
            .filter(person::Column::Id.is_in(people))
            .all(&self.db)
            .await?
            .into_iter()
            .map(|person| (person.id, person.name))
            .collect();
        let read_from = evidence_of.read_from(&self.db).await?;
        Ok(documents
            .into_iter()
            .map(|document| {
                let added_by = document.added_by_person_id;
                let added_by = added_by.and_then(|id| people.get(&id).cloned());
                described(document, added_by, read_from)
            })
            .collect())
    }

    /// A document and the contents of its file.
    pub async fn document_file(&self, id: i32) -> Result<DocumentFile, Error> {
        let (document, evidence_of) = self.find_document(id).await?;
        let read_from = evidence_of.read_from(&self.db).await?;
        let contents = fs::read(self.documents.join(&document.stored_as)).await?;
        let added_by = match document.added_by_person_id {
            Some(person) => person::Entity::find_by_id(person).one(&self.db).await?,
            None => None,
        };
        Ok(DocumentFile {
            document: described(document, added_by.map(|person| person.name), read_from),
            contents,
        })
    }

    /// Removes a document from its purchase or return, moves its file to
    /// the holding folder, and returns what it was.
    ///
    /// The document that a purchase or return was read from stays for as
    /// long as that purchase or return exists (ADR 0007).
    pub async fn remove_document(&self, id: i32) -> Result<Document, Error> {
        let (document, evidence_of) = self.find_document(id).await?;
        let read_from = evidence_of.read_from(&self.db).await?;
        let removed = described(document.clone(), None, read_from);
        if !removed.can_be_removed() {
            return Err(Error::DocumentReadFrom(evidence_of.name()));
        }
        let deleted = document::Entity::delete_by_id(id).exec(&self.db).await?;
        if deleted.rows_affected == 0 {
            return Err(Error::NotFound("document"));
        }
        self.set_aside_document_file(&document).await;
        Ok(removed)
    }

    /// A document of a purchase or return that is not in Trash, and what
    /// it is evidence of.
    async fn find_document(&self, id: i32) -> Result<(document::Model, EvidenceOf), Error> {
        let document = document::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("document"))?;
        let evidence_of = match (document.purchase_id, document.return_id) {
            (Some(purchase), _) => EvidenceOf::Purchase(purchase),
            (None, Some(a_return)) => EvidenceOf::Return(a_return),
            (None, None) => return Err(Error::NotFound("document")),
        };
        match evidence_of.require(&self.db).await {
            Ok(()) => Ok((document, evidence_of)),
            Err(Error::NotFound(_)) => Err(Error::NotFound("document")),
            Err(error) => Err(error),
        }
    }
}

/// The names of the files in a folder, which may not exist yet.
fn file_names(folder: &Path) -> io::Result<BTreeSet<String>> {
    let files = match std::fs::read_dir(folder) {
        Ok(files) => files,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(error),
    };
    files
        .map(|file| Ok(file?.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// Writes a file so that it is in `folder` under `name` whole and flushed
/// to disk, or not under that name at all: after a crash too.
fn write_whole(folder: &Path, name: &str, contents: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let part: PathBuf = folder.join(format!("{name}.part"));
    let written = File::create(&part).and_then(|mut file| {
        file.write_all(contents)?;
        file.sync_all()
    });
    let renamed = written.and_then(|()| std::fs::rename(&part, folder.join(name)));
    if let Err(error) = renamed {
        // Only a part of a file that nobody was told about.
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    // The name is on disk once the folder is.
    File::open(folder)?.sync_all()
}

/// A document as people see it. `read_from` is the document that its
/// purchase or return was read from, if that remembers one.
fn described(
    document: document::Model,
    added_by: Option<String>,
    read_from: Option<i32>,
) -> Document {
    Document {
        read_from: read_from == Some(document.id),
        id: document.id,
        purchase_id: document.purchase_id,
        return_id: document.return_id,
        name: document.name,
        media_type: document.media_type,
        size_bytes: document.size_bytes,
        added_by,
    }
}
