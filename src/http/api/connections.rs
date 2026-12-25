use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, request::Parts},
    routing::{delete, get},
};
use serde::Serialize;

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg, Error,
        connections::{ConnectionDetails, Kind, NewConnection},
    },
    db::{extension_connection, membership, person},
    http::{
        AppState,
        session::{Session, connection_code},
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/extension-connections",
            get(extension_connections).post(connect_extension),
        )
        .route(
            "/extension-connections/{id}",
            delete(revoke_extension_connection),
        )
        .route("/extension", get(connected))
        .route(
            "/ai-client-connections",
            get(ai_client_connections).post(connect_ai_client),
        )
        .route(
            "/ai-client-connections/{id}",
            delete(revoke_ai_client_connection),
        )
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
        let code = connection_code(&parts.headers).ok_or(Error::NotConnected(Kind::Extension))?;
        Ok(Self(
            state.corg.connected_person(Kind::Extension, code).await?,
        ))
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
        match connection_code(&parts.headers) {
            Some(code) => Ok(Self(
                state.corg.connected_person(Kind::Extension, code).await?,
            )),
            None => Ok(Self(Session::from_parts(parts, state).await?.person)),
        }
    }
}

#[derive(Serialize)]
struct Connection {
    id: i32,
    name: String,
    connected_at: String,
    /// What to enter in the extension or the AI client. Only a connection that was just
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
    corg: &Corg,
    person: &person::Model,
    kind: Kind,
) -> Result<Json<Vec<Connection>>, ApiError> {
    let connections = corg.connections(person, kind).await?;
    let connections = connections.into_iter().map(|c| Connection::new(c, None));
    Ok(Json(connections.collect()))
}

async fn connect(
    corg: &Corg,
    person: &person::Model,
    kind: Kind,
    details: ConnectionDetails,
) -> Result<(StatusCode, Json<Connection>), ApiError> {
    let NewConnection { connection, code } = corg.connect(person, kind, details).await?;
    Ok((
        StatusCode::CREATED,
        Json(Connection::new(connection, Some(code))),
    ))
}

async fn extension_connections(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<Vec<Connection>>, ApiError> {
    connections(&corg, &session.person, Kind::Extension).await
}

async fn connect_extension(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(details): Json<ConnectionDetails>,
) -> Result<(StatusCode, Json<Connection>), ApiError> {
    connect(&corg, &session.person, Kind::Extension, details).await
}

async fn revoke_extension_connection(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<StatusCode, ApiError> {
    corg.revoke_connection(&session.person, Kind::Extension, id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn ai_client_connections(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<Vec<Connection>>, ApiError> {
    connections(&corg, &session.person, Kind::AiClient).await
}

async fn connect_ai_client(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(details): Json<ConnectionDetails>,
) -> Result<(StatusCode, Json<Connection>), ApiError> {
    connect(&corg, &session.person, Kind::AiClient, details).await
}

async fn revoke_ai_client_connection(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<StatusCode, ApiError> {
    corg.revoke_connection(&session.person, Kind::AiClient, id)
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
