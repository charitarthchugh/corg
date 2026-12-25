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

use super::{ApiError, SignedIn, connections::Saving};
use crate::{
    app::{
        Corg,
        imports::{Import, Imported, NeedsReview, Outcome},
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
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (upload, fields) = documents::upload_with_fields(form).await?;
    let membership = documents::membership_field(&fields)?;
    let import = corg
        .import_document(&person, membership, &upload.name, upload.contents)
        .await?;
    let (status, body) = imported(&import);
    Ok((status, Json(body)))
}

/// The status and the body that say what an import did. The tool of the
/// MCP server that imports answers with the same body.
pub(in crate::http) fn imported(import: &Import) -> (StatusCode, Value) {
    let status = match import.outcome {
        Outcome::Imported => StatusCode::CREATED,
        Outcome::AlreadyImported | Outcome::InTrash | Outcome::Updated => StatusCode::OK,
    };
    let mut body = json!(import);
    if import.outcome == Outcome::InTrash {
        // Where to restore the purchase or return instead of importing it
        // again.
        let restore = match &import.imported {
            Imported::Purchase(purchase) => format!("/api/trash/purchases/{}/restore", purchase.id),
            Imported::Return(a_return) => format!("/api/trash/returns/{}/restore", a_return.id),
        };
        body["restore"] = json!(restore);
    }
    (status, body)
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
