use axum::{
    Json, Router,
    extract::{
        State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    response::Response,
    routing::{get, post},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, backups::Restored},
    http::{AppState, backups},
};

pub fn router() -> Router<AppState> {
    Router::new().route("/backup", get(create_backup)).route(
        "/backup/restore",
        post(restore_backup).layer(backups::body_limit()),
    )
}

/// Makes a backup of all records and documents and sends it as a file.
async fn create_backup(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, ApiError> {
    Ok(backups::file(corg.create_backup(&session.person).await?))
}

/// Restores the backup in the form's "file" field. Like setup, this is for
/// a new installation, where there is no one yet to sign in.
async fn restore_backup(
    State(corg): State<Corg>,
    form: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Restored>), ApiError> {
    let backup = backups::upload(&corg, form).await?;
    Ok((
        StatusCode::CREATED,
        Json(corg.restore_backup(backup).await?),
    ))
}
