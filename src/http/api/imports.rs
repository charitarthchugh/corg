use axum::{
    Json, Router,
    extract::{
        Path, State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    routing::{get, post},
};

use super::{ApiError, SignedIn, extension::Saving};
use crate::{
    app::{
        Corg,
        imports::{Import, NeedsReview, Outcome},
        purchases::Purchase,
        returns::Return,
    },
    http::{AppState, documents},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/imports", post(import).layer(documents::body_limit()))
        .route("/needs-review", get(needs_review))
        .route("/purchases/{id}/approve", post(approve_purchase))
        .route("/returns/{id}/approve", post(approve_return))
}

/// Imports the document in the form's "file" field as the purchase or the
/// return it is the receipt of. "membership_id" says which membership that
/// was made on. The browser extension saves a page here too, so that it
/// goes the same way as an upload.
async fn import(
    State(corg): State<Corg>,
    Saving(person): Saving,
    form: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Import>), ApiError> {
    let (upload, fields) = documents::upload_with_fields(form).await?;
    let membership = documents::membership_field(&fields)?;
    let import = corg
        .import_document(&person, membership, &upload.name, upload.contents)
        .await?;
    let status = match import.outcome {
        Outcome::Imported => StatusCode::CREATED,
        Outcome::AlreadyImported | Outcome::Updated => StatusCode::OK,
    };
    Ok((status, Json(import)))
}

async fn needs_review(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<NeedsReview>, ApiError> {
    Ok(Json(corg.needs_review().await?))
}

async fn approve_purchase(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<Purchase>, ApiError> {
    Ok(Json(corg.approve_purchase(id).await?))
}

async fn approve_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<Return>, ApiError> {
    Ok(Json(corg.approve_return(id).await?))
}
