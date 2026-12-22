use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Redirect, Response},
    routing::{get, post},
};

use super::{SignedIn, WebError, page};
use crate::{
    app::{
        Corg, Error,
        extension::{ConnectionDetails, MAX_CONNECTION_NAME_LENGTH, NewConnection},
    },
    db::person,
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/extension", get(extension_page))
        .route("/extension/connections", post(connect))
        .route("/extension/connections/{id}/revoke", post(revoke))
}

#[derive(Template)]
#[template(path = "extension.html")]
struct ExtensionPage {
    signed_in_as: String,
    error: Option<String>,
    /// The connection that was just made, with its code.
    made: Option<Made>,
    connections: Vec<ConnectionRow>,
    max_name_length: usize,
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

async fn show(
    corg: &Corg,
    person: person::Model,
    status: StatusCode,
    error: Option<String>,
    made: Option<Made>,
) -> Result<Response, WebError> {
    let connections = corg.extension_connections(&person).await?;
    let connections = connections.into_iter().map(|connection| ConnectionRow {
        id: connection.id,
        name: connection.name,
        connected_on: connection.connected_at.format("%Y-%m-%d").to_string(),
    });
    let template = ExtensionPage {
        signed_in_as: person.name,
        error,
        made,
        connections: connections.collect(),
        max_name_length: MAX_CONNECTION_NAME_LENGTH,
    };
    Ok(page(status, template))
}

async fn extension_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    show(&corg, session.person, StatusCode::OK, None, None).await
}

/// Makes a connection and shows its code, this once.
async fn connect(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(details): Form<ConnectionDetails>,
) -> Result<Response, WebError> {
    match corg.connect_extension(&session.person, details).await {
        Ok(NewConnection { connection, code }) => {
            let made = Made {
                name: connection.name,
                code,
            };
            show(&corg, session.person, StatusCode::OK, None, Some(made)).await
        }
        Err(Error::Invalid(message)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            show(&corg, session.person, status, Some(message), None).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn revoke(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    corg.revoke_extension_connection(&session.person, id)
        .await?;
    Ok(Redirect::to("/extension"))
}
