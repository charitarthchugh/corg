use askama::Template;
use axum::{
    Router,
    extract::{
        State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::get,
};

use super::{SignedIn, WebError, page};
use crate::{
    app::{Corg, Error},
    http::{self, AppState, backups},
};

pub fn router() -> Router<AppState> {
    Router::new().route("/backup", get(create_backup)).route(
        "/setup/restore",
        get(restore_page)
            .post(restore_backup)
            .layer(backups::body_limit()),
    )
}

#[derive(Template)]
#[template(path = "restore_backup.html")]
struct RestorePage {
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "backup_restored.html")]
struct RestoredPage {
    made_on: String,
    photo_models_installed: bool,
}

async fn create_backup(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    Ok(backups::file(corg.create_backup(&session.person).await?))
}

/// Part of setup: it leads to signing in once the installation has an Owner.
async fn restore_page(State(corg): State<Corg>) -> Result<Response, WebError> {
    if !corg.needs_setup().await? {
        return Ok(Redirect::to("/sign-in").into_response());
    }
    Ok(page(StatusCode::OK, RestorePage { error: None }))
}

async fn restore_backup(
    State(corg): State<Corg>,
    form: Result<Multipart, MultipartRejection>,
) -> Result<Response, WebError> {
    let restored = match backups::upload(&corg, form).await {
        Ok(backup) => corg.restore_backup(backup).await,
        Err(error) => Err(error),
    };
    match restored {
        Ok(restored) => {
            let template = RestoredPage {
                made_on: restored.backup_created_at.format("%Y-%m-%d").to_string(),
                photo_models_installed: restored.photo_models_installed,
            };
            Ok(page(StatusCode::CREATED, template))
        }
        // Another backup can be chosen on the same page.
        Err(
            error @ (Error::UnsupportedBackup { .. }
            | Error::DamagedBackup(_)
            | Error::BackupTooLarge { .. }
            | Error::Invalid(_)),
        ) => {
            let (status, message) = http::describe(&error);
            let error = Some(message);
            Ok(page(status, RestorePage { error }))
        }
        Err(error) => Err(error.into()),
    }
}
