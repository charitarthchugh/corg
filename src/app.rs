pub mod memberships;
pub mod purchases;

use std::sync::Arc;

use argon2::{
    Argon2,
    password_hash::{self, PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use chrono::TimeDelta;
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, DatabaseConnection, DbErr, SqlErr, TransactionTrait,
    prelude::*,
};
use sha2::{Digest, Sha256};

use crate::{
    clock::Clock,
    db::{
        installation,
        person::{self, Role},
        session,
    },
};

pub const MIN_PASSWORD_LENGTH: usize = 8;

/// How long a person stays signed in.
pub const SESSION_LENGTH: TimeDelta = TimeDelta::days(30);

/// What Corg can do. The HTTP API and the web pages both call this, so rules
/// and permissions belong here.
#[derive(Clone)]
pub struct Corg {
    db: DatabaseConnection,
    clock: Arc<dyn Clock>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Corg is already set up.")]
    AlreadySetUp,
    #[error("Enter a name.")]
    NameMissing,
    #[error("Choose a password of at least {MIN_PASSWORD_LENGTH} characters.")]
    PasswordTooShort,
    #[error("The name or password is wrong.")]
    WrongCredentials,
    #[error("Sign in first.")]
    NotSignedIn,
    /// Something a person entered cannot be recorded. The message says what to change.
    #[error("{0}")]
    Invalid(String),
    #[error("There is no such {0}.")]
    NotFound(&'static str),
    #[error(transparent)]
    Database(#[from] DbErr),
    #[error("could not hash a password: {0}")]
    PasswordHash(#[from] password_hash::Error),
    #[error("a password hashing task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// What a person signs in with.
#[derive(serde::Deserialize)]
pub struct Credentials {
    pub name: String,
    pub password: String,
}

/// A person who has just signed in, and the secret that proves it from now on.
pub struct SignIn {
    pub person: person::Model,
    pub token: String,
}

impl Corg {
    pub fn new(db: DatabaseConnection, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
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
        let name = owner.name.trim();
        if name.is_empty() {
            return Err(Error::NameMissing);
        }
        if owner.password.chars().count() < MIN_PASSWORD_LENGTH {
            return Err(Error::PasswordTooShort);
        }
        let name = name.to_owned();
        let password_hash = hash_password(owner.password).await?;

        let transaction = self.db.begin().await?;
        installation::ActiveModel {
            id: Set(installation::ONLY_ID),
            set_up_at: Set(self.clock.now()),
        }
        .insert(&transaction)
        .await
        .map_err(|error| match error.sql_err() {
            Some(SqlErr::UniqueConstraintViolation(_)) => Error::AlreadySetUp,
            _ => Error::Database(error),
        })?;
        let owner = person::ActiveModel {
            name: Set(name),
            password_hash: Set(password_hash),
            role: Set(Role::Owner),
            ..Default::default()
        }
        .insert(&transaction)
        .await?;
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
