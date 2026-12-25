use axum::{
    Json, Router,
    extract::{
        Path, State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    response::Response,
    routing::{delete, get},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        documents::{Document, DocumentsCheck},
    },
    http::{
        AppState,
        documents::{self, Disposition},
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/purchases/{id}/documents",
            get(purchase_documents)
                .post(attach_document)
                .layer(documents::body_limit()),
        )
        .route(
            "/returns/{id}/documents",
            get(return_documents)
                .post(attach_document_to_return)
                .layer(documents::body_limit()),
        )
        .route("/documents/check", get(documents_check))
        .route("/documents/{id}", delete(remove_document))
        .route("/documents/{id}/file", get(view_document))
        .route("/documents/{id}/download", get(download_document))
}

/// What Corg found when it started, for the Owner.
async fn documents_check(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<DocumentsCheck>, ApiError> {
    Ok(Json(corg.documents_check(&session.person)?))
}

async fn purchase_documents(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(purchase): Path<i32>,
) -> Result<Json<Vec<Document>>, ApiError> {
    Ok(Json(corg.purchase_documents(purchase).await?))
}

async fn attach_document(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(purchase): Path<i32>,
    form: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Document>), ApiError> {
    let upload = documents::upload(form).await?;
    let document = corg
        .attach_document(&session.person, purchase, &upload.name, upload.contents)
        .await?;
    Ok((StatusCode::CREATED, Json(document)))
}

async fn return_documents(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(a_return): Path<i32>,
) -> Result<Json<Vec<Document>>, ApiError> {
    Ok(Json(corg.return_documents(a_return).await?))
}

async fn attach_document_to_return(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(a_return): Path<i32>,
    form: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Document>), ApiError> {
    let upload = documents::upload(form).await?;
    let document = corg
        .attach_document_to_return(&session.person, a_return, &upload.name, upload.contents)
        .await?;
    Ok((StatusCode::CREATED, Json(document)))
}

async fn view_document(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, ApiError> {
    let file = corg.document_file(id).await?;
    Ok(documents::file(file, Disposition::View))
}

async fn download_document(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, ApiError> {
    let file = corg.document_file(id).await?;
    Ok(documents::file(file, Disposition::Download))
}

async fn remove_document(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<StatusCode, ApiError> {
    corg.remove_document(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
