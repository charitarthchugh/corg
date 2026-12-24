pub mod backups;
pub mod connections;
pub mod dashboard;
pub mod documents;
pub mod imports;
pub mod kept;
mod locks;
pub mod memberships;
pub mod online_orders;
pub mod price_adjustments;
pub mod products;
pub mod purchases;
pub mod read_again;
pub mod returns;
pub mod trash;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use argon2::{
    Argon2,
    password_hash::{self, PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use chrono::TimeDelta;
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, DatabaseConnection, DbErr, QueryOrder, SqlErr,
    TransactionTrait, prelude::*,
};
use sha2::{Digest, Sha256};

use crate::{
    clock::Clock,
    db::{
        cardholder, extension_connection, installation,
        person::{self, Role},
        session,
    },
    import,
    photo_models::{self, PhotoModels},
    photo_reader::{PaddleReader, PhotoReadError, PhotoReader},
    size,
};

pub const MIN_PASSWORD_LENGTH: usize = 8;

pub const MAX_HOUSEHOLD_NAME_LENGTH: usize = 100;

/// The folder of the documents, in the data folder.
const DOCUMENTS: &str = "documents";

/// The holding folder, in the data folder.
const REMOVED_DOCUMENTS: &str = "removed-documents";

/// How long a person stays signed in.
pub const SESSION_LENGTH: TimeDelta = TimeDelta::days(30);

/// What Corg can do. The HTTP API and the web pages both call this, so rules
/// and permissions belong here.
#[derive(Clone)]
pub struct Corg {
    db: DatabaseConnection,
    clock: Arc<dyn Clock>,
    /// The folder that holds the files of the documents.
    documents: Arc<Path>,
    /// The holding folder: where the file of a document goes when the
    /// document is removed. Nothing empties it (ADR 0007).
    removed_documents: Arc<Path>,
    photo_models: PhotoModels,
    open_photo_reader: Arc<OpenPhotoReader>,
    /// The photo reader, once a photo has been read. Opening it takes a
    /// moment, so it is opened once and kept.
    photo_reader: Arc<Mutex<Option<Arc<dyn PhotoReader>>>>,
    /// The largest backup that is restored here, in bytes.
    max_restore_bytes: u64,
    /// Where the files and the documents differed when Corg started.
    documents_check: Arc<Mutex<documents::DocumentsCheck>>,
}

/// Opens a photo reader on the folder that holds the photo-reading models.
pub type OpenPhotoReader =
    dyn Fn(&Path) -> Result<Arc<dyn PhotoReader>, PhotoReadError> + Send + Sync;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Corg is already set up.")]
    AlreadySetUp,
    #[error("Enter a name.")]
    NameMissing,
    #[error("Enter a password of at least {MIN_PASSWORD_LENGTH} characters.")]
    PasswordTooShort,
    #[error("The name or password is incorrect.")]
    WrongCredentials,
    #[error("Enter a household name of at most {MAX_HOUSEHOLD_NAME_LENGTH} characters.")]
    HouseholdNameTooLong,
    #[error("Sign in first.")]
    NotSignedIn,
    /// A program sent a connection code that no connection of its kind has.
    #[error(
        "This connection code does not work. It is possible that a person revoked it. Make a new one in Corg, in {}.",
        .0.page()
    )]
    NotConnected(connections::Kind),
    #[error("Only the Owner can do this.")]
    OwnerOnly,
    #[error("A person already has that name.")]
    NameTaken,
    #[error("That person is not in the household.")]
    NoSuchPerson,
    #[error("You cannot remove yourself. The installation must have an Owner.")]
    CannotRemoveYourself,
    #[error("A membership has at most two cardholders. Remove one first.")]
    MembershipFull,
    /// An order number belongs to one Online Order: the purchase that has it.
    #[error("Online Order {order_number} is already recorded.")]
    OrderAlreadyRecorded {
        order_number: String,
        purchase_id: i32,
    },
    /// Deleting the purchase would make return lines Unmatched, and the
    /// person has not yet said to go on.
    #[error("{}", confirmed_matches_warning(*.return_lines))]
    ConfirmedMatches { return_lines: usize },
    /// The order number belongs to an Online Order that is in Trash.
    #[error("Online Order {order_number} is in Trash. Restore it, and do not record it again.")]
    OrderInTrash {
        order_number: String,
        purchase_id: i32,
    },
    /// Something a person entered cannot be recorded. The message says what to change.
    #[error("{0}")]
    Invalid(String),
    #[error("There is no such {0}.")]
    NotFound(&'static str),
    #[error(
        "That file is too large. A document can be at most {} MB.",
        documents::MAX_DOCUMENT_MEGABYTES
    )]
    DocumentTooLarge,
    #[error("That file is not a PDF, a JPEG or a PNG. Only those can be documents.")]
    UnsupportedDocument,
    /// The document is the one its purchase or return was read from.
    #[error(
        "This {0} was read from this document, so Corg keeps the document. To remove the document, delete the {0}."
    )]
    DocumentReadFrom(&'static str),
    /// Reading a purchase or return again replaces it, and the person has
    /// not yet accepted what will go.
    #[error(
        "{}",
        read_again::warning(
            .what,
            *.confirmed_matches,
            *.matches_of_returns_in_trash,
            *.matches_of_purchases_in_trash,
            *.price_adjustments
        )
    )]
    ReadAgainNotAccepted {
        /// "purchase" or "return".
        what: &'static str,
        /// The confirmed matches that become Unmatched.
        confirmed_matches: usize,
        /// The matches that returns in Trash remember to the purchase,
        /// which restoring such a return no longer brings back. Counted
        /// for a purchase only.
        matches_of_returns_in_trash: Option<usize>,
        /// The matches that purchases in Trash remember to the return,
        /// which restoring such a purchase no longer brings back. Counted
        /// for a return only.
        matches_of_purchases_in_trash: Option<usize>,
        /// The Price Adjustments that are removed. A return has none.
        price_adjustments: Option<usize>,
    },
    /// The purchase or return was entered by hand, or was imported before
    /// Corg remembered the document it was read from.
    #[error(
        "Corg has no document that it read this {0} from, so it cannot read it again. A {0} that was entered by hand, or imported by an older Corg, has none."
    )]
    NoDocumentToReadAgain(&'static str),
    /// The document of a purchase or return cannot be read again, or it
    /// reads as something else. The words say what Corg found.
    #[error("{0} Corg changed nothing.")]
    NotReadAgain(String),
    /// An uploaded document that no purchase could be read from.
    #[error("{0} You can enter it by hand.")]
    Unreadable(#[from] import::Unreadable),
    /// A backup can only be restored into a new, empty installation.
    #[error(
        "This installation is already set up. You can restore a backup only into a new, empty installation."
    )]
    RestoreOverData,
    #[error(
        "That backup has format version {format_version}. This Corg restores only format version {}, and restored nothing. Use the version of Corg that made the backup, or a newer version.",
        backups::FORMAT_VERSION
    )]
    UnsupportedBackup { format_version: u64 },
    /// What was uploaded to restore is not a whole backup. The words say
    /// what is wrong with it.
    #[error(
        "That file is not a Corg backup, or it is damaged or incomplete: {0}. Corg restored nothing."
    )]
    DamagedBackup(&'static str),
    /// A backup, or the documents packed in it, is more than this
    /// installation takes in to restore.
    #[error(
        "That backup, or its content, is larger than {}, the maximum that this installation restores. Corg restored nothing. To restore a larger backup, start Corg with a higher CORG_MAX_RESTORE_MB.",
        size::readable(*.max_bytes)
    )]
    BackupTooLarge { max_bytes: u64 },
    #[error(transparent)]
    Database(#[from] DbErr),
    #[error("could not use the document folder: {0}")]
    DocumentFolder(#[from] std::io::Error),
    #[error("could not hash a password: {0}")]
    PasswordHash(#[from] password_hash::Error),
    #[error("a task that runs beside the requests failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

fn confirmed_matches_warning(return_lines: usize) -> String {
    if return_lines == 1 {
        "1 return line has a confirmed match to this purchase. If you delete the purchase, it becomes Unmatched."
            .to_owned()
    } else {
        format!(
            "{return_lines} return lines have a confirmed match to this purchase. If you delete the purchase, they become Unmatched."
        )
    }
}

/// What a person signs in with.
#[derive(serde::Deserialize)]
pub struct Credentials {
    pub name: String,
    pub password: String,
}

/// What the Owner can change about the installation.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Settings {
    /// Empty until the Owner chooses one.
    pub household_name: String,
}

/// A person who has just signed in, and the secret that proves it from now on.
pub struct SignIn {
    pub person: person::Model,
    pub token: String,
}

impl Corg {
    /// `data_dir` is the folder for the installation's data that is not
    /// in the database. The folder of the documents in it is created when
    /// the first document is attached.
    pub fn new(
        db: DatabaseConnection,
        clock: Arc<dyn Clock>,
        photo_models: PhotoModels,
        data_dir: &Path,
    ) -> Self {
        Self {
            db,
            clock,
            photo_models,
            documents: data_dir.join(DOCUMENTS).into(),
            removed_documents: data_dir.join(REMOVED_DOCUMENTS).into(),
            open_photo_reader: Arc::new(|models| Ok(Arc::new(PaddleReader::from_folder(models)?))),
            photo_reader: Arc::default(),
            max_restore_bytes: backups::MAX_RESTORE_BYTES,
            documents_check: Arc::default(),
        }
    }

    /// Restores a backup of at most this many bytes, in place of
    /// [`backups::MAX_RESTORE_BYTES`].
    pub fn restoring_at_most(mut self, bytes: u64) -> Self {
        self.max_restore_bytes = bytes;
        self
    }

    /// Reads photos with what `open` gives in place of the PaddleOCR models,
    /// so that tests can replace the photo reader.
    pub fn with_photo_reader(mut self, open: Arc<OpenPhotoReader>) -> Self {
        self.open_photo_reader = open;
        self
    }

    /// Whether the photo-reading models are installed, for everyone to
    /// see: without them a photo is not read.
    pub fn can_read_photos(&self) -> bool {
        self.photo_models.are_installed()
    }

    /// Whether the installation is still waiting for its Owner.
    pub async fn needs_setup(&self) -> Result<bool, Error> {
        let installation = installation::Entity::find_by_id(installation::ONLY_ID)
            .one(&self.db)
            .await?;
        Ok(installation.is_none())
    }

    /// Creates the Owner, signs them in and closes setup for good.
    pub async fn set_up(&self, owner: Credentials) -> Result<SignIn, Error> {
        if !self.needs_setup().await? {
            return Err(Error::AlreadySetUp);
        }
        let owner = new_person(owner, Role::Owner).await?;

        let transaction = self.db.begin().await?;
        installation::ActiveModel {
            id: Set(installation::ONLY_ID),
            set_up_at: Set(self.clock.now()),
            household_name: Set(String::new()),
        }
        .insert(&transaction)
        .await
        .map_err(|error| match error.sql_err() {
            Some(SqlErr::UniqueConstraintViolation(_)) => Error::AlreadySetUp,
            _ => Error::Database(error),
        })?;
        let owner = owner.insert(&transaction).await?;
        let sign_in = self.start_session(&transaction, owner).await?;
        transaction.commit().await?;
        Ok(sign_in)
    }

    pub async fn sign_in(&self, credentials: Credentials) -> Result<SignIn, Error> {
        let person = person::Entity::find()
            .filter(person::Column::Name.eq(credentials.name.trim()))
            .one(&self.db)
            .await?;
        let Some(person) = person else {
            // Take as long as for a wrong password, so that the time does not
            // reveal which names exist.
            hash_password(credentials.password).await?;
            return Err(Error::WrongCredentials);
        };
        verify_password(credentials.password, person.password_hash.clone()).await?;
        self.start_session(&self.db, person).await
    }

    /// Ends the session that `token` belongs to.
    pub async fn sign_out(&self, token: &str) -> Result<(), Error> {
        session::Entity::delete_by_id(hash_token(token))
            .exec(&self.db)
            .await?;
        Ok(())
    }

    /// The person signed in with `token`.
    pub async fn signed_in_person(&self, token: &str) -> Result<person::Model, Error> {
        let found = session::Entity::find_by_id(hash_token(token))
            .find_also_related(person::Entity)
            .one(&self.db)
            .await?;
        match found {
            Some((session, Some(person))) if session.expires_at > self.clock.now() => Ok(person),
            _ => Err(Error::NotSignedIn),
        }
    }

    /// Everyone in the household, in the order they were added.
    pub async fn people(&self, actor: &person::Model) -> Result<Vec<person::Model>, Error> {
        owner_only(actor)?;
        Ok(person::Entity::find()
            .order_by_asc(person::Column::Id)
            .all(&self.db)
            .await?)
    }

    /// Adds a person to the household as a Member.
    pub async fn add_member(
        &self,
        actor: &person::Model,
        member: Credentials,
    ) -> Result<person::Model, Error> {
        owner_only(actor)?;
        let member = new_person(member, Role::Member).await?;
        member
            .insert(&self.db)
            .await
            .map_err(|error| match error.sql_err() {
                Some(SqlErr::UniqueConstraintViolation(_)) => Error::NameTaken,
                _ => Error::Database(error),
            })
    }

    /// Takes away a person's access. Their sessions and their connections,
    /// of the extension and of AI clients, end with it, and they are taken off their memberships.
    pub async fn remove_person(&self, actor: &person::Model, id: i32) -> Result<(), Error> {
        owner_only(actor)?;
        if id == actor.id {
            return Err(Error::CannotRemoveYourself);
        }
        let transaction = self.db.begin().await?;
        session::Entity::delete_many()
            .filter(session::Column::PersonId.eq(id))
            .exec(&transaction)
            .await?;
        extension_connection::Entity::delete_many()
            .filter(extension_connection::Column::PersonId.eq(id))
            .exec(&transaction)
            .await?;
        cardholder::Entity::delete_many()
            .filter(cardholder::Column::PersonId.eq(id))
            .exec(&transaction)
            .await?;
        let removed = person::Entity::delete_by_id(id).exec(&transaction).await?;
        if removed.rows_affected == 0 {
            return Err(Error::NoSuchPerson);
        }
        transaction.commit().await?;
        Ok(())
    }

    pub async fn settings(&self, actor: &person::Model) -> Result<Settings, Error> {
        owner_only(actor)?;
        Ok(Settings {
            household_name: self.household_name().await?,
        })
    }

    pub async fn change_settings(
        &self,
        actor: &person::Model,
        settings: Settings,
    ) -> Result<Settings, Error> {
        owner_only(actor)?;
        let household_name = settings.household_name.trim();
        if household_name.chars().count() > MAX_HOUSEHOLD_NAME_LENGTH {
            return Err(Error::HouseholdNameTooLong);
        }
        let installation = installation::ActiveModel {
            id: Set(installation::ONLY_ID),
            household_name: Set(household_name.to_owned()),
            ..Default::default()
        }
        .update(&self.db)
        .await?;
        Ok(Settings {
            household_name: installation.household_name,
        })
    }

    /// Whether the photo-reading models are installed, and how a download
    /// of them is going.
    pub fn photo_models(&self, actor: &person::Model) -> Result<photo_models::Status, Error> {
        owner_only(actor)?;
        Ok(self.photo_models.status())
    }

    /// Starts downloading the photo-reading models, unless they are
    /// installed or already on their way.
    pub fn download_photo_models(
        &self,
        actor: &person::Model,
    ) -> Result<photo_models::Status, Error> {
        owner_only(actor)?;
        Ok(self.photo_models.start_download())
    }

    /// What the household calls itself, for everyone in it to see. Empty
    /// until the Owner chooses a name.
    pub async fn household_name(&self) -> Result<String, Error> {
        let installation = installation::Entity::find_by_id(installation::ONLY_ID)
            .one(&self.db)
            .await?;
        Ok(installation.map_or_else(String::new, |installation| installation.household_name))
    }

    async fn start_session(
        &self,
        db: &impl ConnectionTrait,
        person: person::Model,
    ) -> Result<SignIn, Error> {
        let now = self.clock.now();
        session::Entity::delete_many()
            .filter(session::Column::ExpiresAt.lte(now))
            .exec(db)
            .await?;
        let token = hex::encode(rand::random::<[u8; 32]>());
        session::ActiveModel {
            token_hash: Set(hash_token(&token)),
            person_id: Set(person.id),
            expires_at: Set(now + SESSION_LENGTH),
        }
        .insert(db)
        .await?;
        Ok(SignIn { person, token })
    }
}

/// People, settings and backups are the Owner's to manage.
fn owner_only(actor: &person::Model) -> Result<(), Error> {
    match actor.role {
        Role::Owner => Ok(()),
        Role::Member => Err(Error::OwnerOnly),
    }
}

/// Checks what a new person will sign in with, ready to be saved.
async fn new_person(credentials: Credentials, role: Role) -> Result<person::ActiveModel, Error> {
    let name = credentials.name.trim();
    if name.is_empty() {
        return Err(Error::NameMissing);
    }
    if credentials.password.chars().count() < MIN_PASSWORD_LENGTH {
        return Err(Error::PasswordTooShort);
    }
    let name = name.to_owned();
    let password_hash = hash_password(credentials.password).await?;
    Ok(person::ActiveModel {
        name: Set(name),
        password_hash: Set(password_hash),
        role: Set(role),
        ..Default::default()
    })
}

/// Tokens are long and random, so unlike passwords they need no slow hash.
fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

/// Hashing is slow on purpose, so it runs where it does not hold up other
/// requests.
async fn hash_password(password: String) -> Result<String, Error> {
    tokio::task::spawn_blocking(move || {
        Ok(Argon2::default()
            .hash_password(password.as_bytes())?
            .to_string())
    })
    .await?
}

async fn verify_password(password: String, hash: String) -> Result<(), Error> {
    tokio::task::spawn_blocking(move || {
        let hash = PasswordHash::new(&hash).map_err(password_hash::Error::from)?;
        match Argon2::default().verify_password(password.as_bytes(), &hash) {
            Err(password_hash::Error::PasswordInvalid) => Err(Error::WrongCredentials),
            result => Ok(result?),
        }
    })
    .await?
}
