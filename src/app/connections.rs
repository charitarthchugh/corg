//! Connections between a program and the installation: the browser
//! extension, or an AI client. A program proves who it acts for with a
//! connection code. The code of the extension opens nothing but saving a
//! page, and the code of an AI client opens nothing but the MCP server.

use sea_orm::{ActiveValue::Set, QueryOrder, prelude::*};

use super::{Corg, Error, hash_token};
pub use crate::db::extension_connection::Kind;
use crate::db::{extension_connection, person};

pub const MAX_CONNECTION_NAME_LENGTH: usize = 100;

impl Kind {
    /// The page in Corg where a person makes and revokes these connections.
    pub fn page(self) -> &'static str {
        match self {
            Self::Extension => "Browser Extension",
            Self::AiClient => "AI Clients",
        }
    }

    /// What a person can name such a connection after.
    fn named_after(self) -> &'static str {
        match self {
            Self::Extension => "browser",
            Self::AiClient => "AI client",
        }
    }
}

/// What a person enters to make a connection.
#[derive(serde::Deserialize)]
pub struct ConnectionDetails {
    /// What to call the connection, such as the browser it is for.
    pub name: String,
}

/// A connection that was just made, and the code to enter in the program.
/// The code cannot be shown again.
pub struct NewConnection {
    pub connection: extension_connection::Model,
    pub code: String,
}

impl Corg {
    /// The connections of one kind that a person has made, oldest first.
    pub async fn connections(
        &self,
        person: &person::Model,
        kind: Kind,
    ) -> Result<Vec<extension_connection::Model>, Error> {
        Ok(extension_connection::Entity::find()
            .filter(extension_connection::Column::PersonId.eq(person.id))
            .filter(extension_connection::Column::Kind.eq(kind))
            .order_by_asc(extension_connection::Column::Id)
            .all(&self.db)
            .await?)
    }

    /// Makes a connection for a program of this kind to act as `person`.
    pub async fn connect(
        &self,
        person: &person::Model,
        kind: Kind,
        details: ConnectionDetails,
    ) -> Result<NewConnection, Error> {
        let name = details.name.trim();
        if name.is_empty() {
            return Err(Error::Invalid(format!(
                "Enter a name for the connection, for example the name of the {}.",
                kind.named_after()
            )));
        }
        if name.chars().count() > MAX_CONNECTION_NAME_LENGTH {
            return Err(Error::Invalid(format!(
                "Enter a name of at most {MAX_CONNECTION_NAME_LENGTH} characters."
            )));
        }
        let code = hex::encode(rand::random::<[u8; 32]>());
        let connection = extension_connection::ActiveModel {
            person_id: Set(person.id),
            kind: Set(kind),
            name: Set(name.to_owned()),
            code_hash: Set(hash_token(&code)),
            connected_at: Set(self.clock.now()),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(NewConnection { connection, code })
    }

    /// Revokes one of a person's own connections of this kind: its code
    /// stops working at once.
    pub async fn revoke_connection(
        &self,
        person: &person::Model,
        kind: Kind,
        id: i32,
    ) -> Result<(), Error> {
        let revoked = extension_connection::Entity::delete_many()
            .filter(extension_connection::Column::Id.eq(id))
            .filter(extension_connection::Column::PersonId.eq(person.id))
            .filter(extension_connection::Column::Kind.eq(kind))
            .exec(&self.db)
            .await?;
        if revoked.rows_affected == 0 {
            return Err(Error::NotFound("connection"));
        }
        Ok(())
    }

    /// The person a program of this kind acts as with this connection
    /// code. A code that was made for the other kind is refused.
    pub async fn connected_person(&self, kind: Kind, code: &str) -> Result<person::Model, Error> {
        let found = extension_connection::Entity::find()
            .filter(extension_connection::Column::CodeHash.eq(hash_token(code)))
            .filter(extension_connection::Column::Kind.eq(kind))
            .find_also_related(person::Entity)
            .one(&self.db)
            .await?;
        match found {
            Some((_, Some(person))) => Ok(person),
            _ => Err(Error::NotConnected(kind)),
        }
    }
}
