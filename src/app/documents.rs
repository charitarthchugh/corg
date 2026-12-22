use std::{collections::HashMap, io::ErrorKind};

use sea_orm::{ActiveValue::Set, ConnectionTrait, QueryOrder, prelude::*};
use serde::Serialize;
use tokio::fs;

use super::{Corg, Error};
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
}

/// A document with the contents of its file, exactly as they were attached.
pub struct DocumentFile {
    pub document: Document,
    pub contents: Vec<u8>,
}

impl MediaType {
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
            return Err(Error::Invalid("Choose a file to attach.".to_owned()));
        }
        if contents.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::DocumentTooLarge);
        }
        let media_type = MediaType::of(&contents).ok_or(Error::UnsupportedDocument)?;
        let document = self
            .store(&self.db, added_by, evidence_of, name, media_type, contents)
            .await?;
        Ok(described(document, Some(added_by.name.clone())))
    }

    /// Keeps a file as a document of a purchase or return: the file in the document
    /// folder and its record in `db`. If `db` is a transaction that is
    /// then abandoned, the caller removes the file with
    /// [`Self::discard_document_file`].
    pub(super) async fn store_document(
        &self,
        db: &impl ConnectionTrait,
        added_by: &person::Model,
        evidence_of: EvidenceOf,
        name: &str,
        media_type: MediaType,
        contents: Vec<u8>,
    ) -> Result<document::Model, Error> {
        self.store(db, added_by, evidence_of, name, media_type, contents)
            .await
    }

    async fn store(
        &self,
        db: &impl ConnectionTrait,
        added_by: &person::Model,
        evidence_of: EvidenceOf,
        name: &str,
        media_type: MediaType,
        contents: Vec<u8>,
    ) -> Result<document::Model, Error> {
        let stored_as = hex::encode(rand::random::<[u8; 16]>());
        let path = self.documents.join(&stored_as);
        fs::create_dir_all(&*self.documents).await?;
        fs::write(&path, &contents).await?;
        let document = document::ActiveModel {
            purchase_id: Set(evidence_of.purchase_id()),
            return_id: Set(evidence_of.return_id()),
            name: Set(tidy_name(name)),
            media_type: Set(media_type),
            size_bytes: Set(contents.len() as i64),
            stored_as: Set(stored_as),
            added_by_person_id: Set(Some(added_by.id)),
            added_at: Set(self.clock.now()),
            ..Default::default()
        }
        .insert(db)
        .await;
        match document {
            Ok(document) => Ok(document),
            Err(error) => {
                // Without its record, nothing would ever remove the file.
                let _ = fs::remove_file(&path).await;
                Err(error.into())
            }
        }
    }

    /// Removes the file of a document whose record was never kept.
    pub(super) async fn discard_document_file(&self, document: &document::Model) {
        let _ = fs::remove_file(self.documents.join(&document.stored_as)).await;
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
        Ok(documents
            .into_iter()
            .map(|document| {
                let added_by = document.added_by_person_id;
                let added_by = added_by.and_then(|id| people.get(&id).cloned());
                described(document, added_by)
            })
            .collect())
    }

    /// A document and the contents of its file.
    pub async fn document_file(&self, id: i32) -> Result<DocumentFile, Error> {
        let document = self.find_document(id).await?;
        let contents = fs::read(self.documents.join(&document.stored_as)).await?;
        let added_by = match document.added_by_person_id {
            Some(person) => person::Entity::find_by_id(person).one(&self.db).await?,
            None => None,
        };
        Ok(DocumentFile {
            document: described(document, added_by.map(|person| person.name)),
            contents,
        })
    }

    /// Removes a document and its file, and returns what it was.
    pub async fn remove_document(&self, id: i32) -> Result<Document, Error> {
        let document = self.find_document(id).await?;
        let removed = document::Entity::delete_by_id(id).exec(&self.db).await?;
        if removed.rows_affected == 0 {
            return Err(Error::NotFound("document"));
        }
        match fs::remove_file(self.documents.join(&document.stored_as)).await {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        Ok(described(document, None))
    }

    /// A document of a purchase or return that is not in Trash.
    async fn find_document(&self, id: i32) -> Result<document::Model, Error> {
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
            Ok(()) => Ok(document),
            Err(Error::NotFound(_)) => Err(Error::NotFound("document")),
            Err(error) => Err(error),
        }
    }
}

fn described(document: document::Model, added_by: Option<String>) -> Document {
    Document {
        id: document.id,
        purchase_id: document.purchase_id,
        return_id: document.return_id,
        name: document.name,
        media_type: document.media_type,
        size_bytes: document.size_bytes,
        added_by,
    }
}
