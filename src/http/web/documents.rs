use axum::{
    Router,
    extract::{
        Path, State,
        multipart::{Multipart, MultipartRejection},
    },
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

use super::{Shell, SignedIn, WebError, purchases::show_purchase};
use crate::{
    app::{Corg, Error},
    http::{
        AppState,
        documents::{self, Disposition},
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/purchases/{id}/documents",
            post(attach_document).layer(documents::body_limit()),
        )
        .route("/documents/{id}/file", get(view_document))
        .route("/documents/{id}/download", get(download_document))
        .route("/documents/{id}/remove", post(remove_document))
}

/// Goes back to the purchase, or shows it with why the file was refused.
async fn attach_document(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(purchase): Path<i32>,
    form: Result<Multipart, MultipartRejection>,
) -> Result<Response, WebError> {
    let attached = match documents::upload(form).await {
        Ok(upload) => {
            corg.attach_document(&session.person, purchase, &upload.name, upload.contents)
                .await
        }
        Err(error) => Err(error),
    };
    match attached {
        Ok(_) => Ok(Redirect::to(&format!("/purchases/{purchase}")).into_response()),
        Err(error @ (Error::Invalid(_) | Error::DocumentTooLarge | Error::UnsupportedDocument)) => {
            let (status, message) = crate::http::describe(&error);
            show_purchase(
                &corg,
                Shell::of(&session.person),
                purchase,
                status,
                Some(message),
            )
            .await
        }
        Err(error) => Err(error.into()),
    }
}

async fn view_document(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let file = corg.document_file(id).await?;
    Ok(documents::file(file, Disposition::View))
}

async fn download_document(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let file = corg.document_file(id).await?;
    Ok(documents::file(file, Disposition::Download))
}

async fn remove_document(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    let removed = corg.remove_document(id).await?;
    Ok(Redirect::to(
        &match (removed.purchase_id, removed.return_id) {
            (Some(purchase), _) => format!("/purchases/{purchase}"),
            (None, Some(a_return)) => format!("/returns/{a_return}"),
            (None, None) => "/".to_owned(),
        },
    ))
}
