//! Connections between the browser extension and the installation. An
//! extension proves who it saves pages for with a connection code, which
//! opens nothing but saving a page.

use sea_orm::{ActiveValue::Set, QueryOrder, prelude::*};

use super::{Corg, Error, hash_token};
use crate::db::{extension_connection, person};

pub const MAX_CONNECTION_NAME_LENGTH: usize = 100;

/// What a person enters to connect an extension.
#[derive(serde::Deserialize)]
pub struct ConnectionDetails {
    /// What to call the connection, such as the browser it is for.
    pub name: String,
}

/// A connection that was just made, and the code to enter in the extension.
/// The code cannot be shown again.
pub struct NewConnection {
    pub connection: extension_connection::Model,
    pub code: String,
}

impl Corg {
    /// The extensions a person has connected, oldest first.
    pub async fn extension_connections(
        &self,
        person: &person::Model,
    ) -> Result<Vec<extension_connection::Model>, Error> {
        Ok(extension_connection::Entity::find()
            .filter(extension_connection::Column::PersonId.eq(person.id))
            .order_by_asc(extension_connection::Column::Id)
            .all(&self.db)
            .await?)
    }

    /// Makes a connection for an extension to save pages as `person`.
    pub async fn connect_extension(
        &self,
        person: &person::Model,
        details: ConnectionDetails,
    ) -> Result<NewConnection, Error> {
        let name = details.name.trim();
        if name.is_empty() {
            return Err(Error::Invalid(
                "Enter a name for the connection, for example the name of the browser.".to_owned(),
            ));
        }
        if name.chars().count() > MAX_CONNECTION_NAME_LENGTH {
            return Err(Error::Invalid(format!(
                "Enter a name of at most {MAX_CONNECTION_NAME_LENGTH} characters."
            )));
        }
        let code = hex::encode(rand::random::<[u8; 32]>());
        let connection = extension_connection::ActiveModel {
            person_id: Set(person.id),
            name: Set(name.to_owned()),
            code_hash: Set(hash_token(&code)),
            connected_at: Set(self.clock.now()),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(NewConnection { connection, code })
    }

    /// Revokes one of a person's own connections: its code stops working
    /// at once.
    pub async fn revoke_extension_connection(
        &self,
        person: &person::Model,
        id: i32,
    ) -> Result<(), Error> {
        let revoked = extension_connection::Entity::delete_many()
            .filter(extension_connection::Column::Id.eq(id))
            .filter(extension_connection::Column::PersonId.eq(person.id))
            .exec(&self.db)
            .await?;
        if revoked.rows_affected == 0 {
            return Err(Error::NotFound("connection"));
        }
        Ok(())
    }

    /// The person an extension with this connection code saves pages as.
    pub async fn connected_person(&self, code: &str) -> Result<person::Model, Error> {
        let found = extension_connection::Entity::find()
            .filter(extension_connection::Column::CodeHash.eq(hash_token(code)))
            .find_also_related(person::Entity)
            .one(&self.db)
            .await?;
        match found {
            Some((_, Some(person))) => Ok(person),
            _ => Err(Error::NotConnected),
        }
    }
}
