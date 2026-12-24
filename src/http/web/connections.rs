use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Redirect, Response},
    routing::{get, post},
};

use super::{Shell, SignedIn, WebError, page};
use crate::{
    app::{
        Corg, Error,
        connections::{ConnectionDetails, Kind, MAX_CONNECTION_NAME_LENGTH, NewConnection},
    },
    db::person,
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/extension", get(extension_page))
        .route("/extension/connections", post(connect_extension))
        .route(
            "/extension/connections/{id}/revoke",
            post(revoke_extension_connection),
        )
        .route("/ai-clients", get(ai_clients_page))
        .route("/ai-clients/connections", post(connect_ai_client))
        .route(
            "/ai-clients/connections/{id}/revoke",
            post(revoke_ai_client_connection),
        )
}

/// What the page of either kind of connection shows.
struct Connections {
    shell: Shell,
    error: Option<String>,
    /// The connection that was just made, with its code.
    made: Option<Made>,
    connections: Vec<ConnectionRow>,
    max_name_length: usize,
}

#[derive(Template)]
#[template(path = "extension.html")]
struct ExtensionPage(Connections);

#[derive(Template)]
#[template(path = "ai_clients.html")]
struct AiClientsPage(Connections);

impl std::ops::Deref for ExtensionPage {
    type Target = Connections;

    fn deref(&self) -> &Connections {
        &self.0
    }
}

impl std::ops::Deref for AiClientsPage {
    type Target = Connections;

    fn deref(&self) -> &Connections {
        &self.0
    }
}

struct Made {
    name: String,
    code: String,
}

struct ConnectionRow {
    id: i32,
    name: String,
    connected_on: String,
}

/// Where the page of a kind of connection is.
fn path(kind: Kind) -> &'static str {
    match kind {
        Kind::Extension => "/extension",
        Kind::AiClient => "/ai-clients",
    }
}

async fn show(
    corg: &Corg,
    person: person::Model,
    kind: Kind,
    status: StatusCode,
    error: Option<String>,
    made: Option<Made>,
) -> Result<Response, WebError> {
    let connections = corg.connections(&person, kind).await?;
    let connections = connections.into_iter().map(|connection| ConnectionRow {
        id: connection.id,
        name: connection.name,
        connected_on: connection.connected_at.format("%Y-%m-%d").to_string(),
    });
    let shown = Connections {
        shell: Shell::of(&person),
        error,
        made,
        connections: connections.collect(),
        max_name_length: MAX_CONNECTION_NAME_LENGTH,
    };
    Ok(match kind {
        Kind::Extension => page(status, ExtensionPage(shown)),
        Kind::AiClient => page(status, AiClientsPage(shown)),
    })
}

/// Makes a connection and shows its code, this once.
async fn connect(
    corg: &Corg,
    person: person::Model,
    kind: Kind,
    details: ConnectionDetails,
) -> Result<Response, WebError> {
    match corg.connect(&person, kind, details).await {
        Ok(NewConnection { connection, code }) => {
            let made = Made {
                name: connection.name,
                code,
            };
            show(corg, person, kind, StatusCode::OK, None, Some(made)).await
        }
        Err(Error::Invalid(message)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            show(corg, person, kind, status, Some(message), None).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn revoke(
    corg: &Corg,
    person: &person::Model,
    kind: Kind,
    id: i32,
) -> Result<Redirect, WebError> {
    corg.revoke_connection(person, kind, id).await?;
    Ok(Redirect::to(path(kind)))
}

async fn extension_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let kind = Kind::Extension;
    show(&corg, session.person, kind, StatusCode::OK, None, None).await
}

async fn connect_extension(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(details): Form<ConnectionDetails>,
) -> Result<Response, WebError> {
    connect(&corg, session.person, Kind::Extension, details).await
}

async fn revoke_extension_connection(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    revoke(&corg, &session.person, Kind::Extension, id).await
}

async fn ai_clients_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let kind = Kind::AiClient;
    show(&corg, session.person, kind, StatusCode::OK, None, None).await
}

async fn connect_ai_client(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(details): Form<ConnectionDetails>,
) -> Result<Response, WebError> {
    connect(&corg, session.person, Kind::AiClient, details).await
}

async fn revoke_ai_client_connection(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    revoke(&corg, &session.person, Kind::AiClient, id).await
}
