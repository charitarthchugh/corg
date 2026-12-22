use axum::{
    Json, Router,
    extract::{
        Path, State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    routing::{get, post},
};

use serde_json::{Value, json};

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        imports::{NeedsReview, Outcome},
        purchases::Purchase,
    },
    http::{AppState, documents},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/imports", post(import).layer(documents::body_limit()))
        .route("/needs-review", get(needs_review))
        .route("/purchases/{id}/approve", post(approve_purchase))
}

/// Imports the document in the form's "file" field. "membership_id" says
/// which membership the purchase was made on.
async fn import(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    form: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (upload, fields) = documents::upload_with_fields(form).await?;
    let membership = documents::membership_field(&fields)?;
    let import = corg
        .import_document(&session.person, membership, &upload.name, upload.contents)
        .await?;
    let status = match import.outcome {
        Outcome::Imported => StatusCode::CREATED,
        Outcome::AlreadyImported | Outcome::InTrash | Outcome::Updated => StatusCode::OK,
    };
    let mut body = json!(import);
    if import.outcome == Outcome::InTrash {
        // Where to restore the purchase instead of importing it again.
        let restore = format!("/api/trash/purchases/{}/restore", import.purchase.id);
        body["restore"] = json!(restore);
    }
    Ok((status, Json(body)))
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
