use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, header::AUTHORIZATION, request::Parts},
    routing::{delete, get},
};
use serde::Serialize;

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg, Error,
        extension::{ConnectionDetails, NewConnection},
    },
    db::{extension_connection, membership, person},
    http::{AppState, session::Session},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/extension-connections", get(connections).post(connect))
        .route("/extension-connections/{id}", delete(revoke))
        .route("/extension", get(connected))
}

/// The person a connected extension acts for: the request carries a
/// connection code as a Bearer credential.
struct Connected(person::Model);

impl FromRequestParts<AppState> for Connected {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let code = connection_code(parts).ok_or(Error::NotConnected)?;
        Ok(Self(state.corg.connected_person(code).await?))
    }
}

/// The person saving a page: connected through the extension, or signed in.
pub(super) struct Saving(pub(super) person::Model);

impl FromRequestParts<AppState> for Saving {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match connection_code(parts) {
            Some(code) => Ok(Self(state.corg.connected_person(code).await?)),
            None => Ok(Self(Session::from_parts(parts, state).await?.person)),
        }
    }
}

fn connection_code(parts: &Parts) -> Option<&str> {
    let credential = parts.headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, code) = credential.split_once(' ')?;
    scheme.eq_ignore_ascii_case("Bearer").then(|| code.trim())
}

#[derive(Serialize)]
struct Connection {
    id: i32,
    name: String,
    connected_at: String,
    /// What to enter in the extension. Only a connection that was just
    /// made has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
}

impl Connection {
    fn new(connection: extension_connection::Model, code: Option<String>) -> Self {
        Self {
            id: connection.id,
            name: connection.name,
            connected_at: connection.connected_at.to_rfc3339(),
            code,
        }
    }
}

/// What the extension shows about the installation it is connected to.
#[derive(Serialize)]
struct ConnectedTo {
    /// The name of the person it saves pages as.
    person: String,
    household_name: String,
    /// The memberships a saved page can be made on.
    memberships: Vec<membership::Model>,
}

async fn connections(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<Vec<Connection>>, ApiError> {
    let connections = corg.extension_connections(&session.person).await?;
    let connections = connections.into_iter().map(|c| Connection::new(c, None));
    Ok(Json(connections.collect()))
}

async fn connect(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(details): Json<ConnectionDetails>,
) -> Result<(StatusCode, Json<Connection>), ApiError> {
    let NewConnection { connection, code } =
        corg.connect_extension(&session.person, details).await?;
    Ok((
        StatusCode::CREATED,
        Json(Connection::new(connection, Some(code))),
    ))
}

async fn revoke(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<StatusCode, ApiError> {
    corg.revoke_extension_connection(&session.person, id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn connected(
    State(corg): State<Corg>,
    Connected(person): Connected,
) -> Result<Json<ConnectedTo>, ApiError> {
    Ok(Json(ConnectedTo {
        person: person.name,
        household_name: corg.household_name().await?,
        memberships: corg.memberships().await?,
    }))
}
