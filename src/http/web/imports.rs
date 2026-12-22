use askama::Template;
use axum::{
    Router,
    extract::{
        Path, State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

use super::{SignedIn, WebError, page, purchases::bought};
use crate::{
    app::{Corg, Error, documents::MAX_DOCUMENT_BYTES, imports::Outcome},
    db::membership,
    http::{AppState, documents},
    money,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/import",
            get(import_page).post(import).layer(documents::body_limit()),
        )
        .route("/needs-review", get(needs_review_page))
        .route("/purchases/{id}/approve", post(approve_purchase))
}

#[derive(Template)]
#[template(path = "import.html")]
struct ImportPage {
    signed_in_as: String,
    error: Option<String>,
    /// Whether the error is about a document that Corg cannot read, which
    /// a person can enter by hand instead.
    enter_by_hand: bool,
    /// The purchase in Trash that the receipt was imported as before.
    in_trash: Option<i32>,
    memberships: Vec<membership::Model>,
    max_document_megabytes: usize,
}

/// What importing an Online Order again changed and what it left alone.
#[derive(Template)]
#[template(path = "imported_again.html")]
struct ImportedAgainPage {
    signed_in_as: String,
    id: i32,
    order_number: String,
    changed: Vec<String>,
    left_alone: Vec<String>,
}

#[derive(Template)]
#[template(path = "needs_review.html")]
struct NeedsReviewPage {
    signed_in_as: String,
    purchases: Vec<ReviewRow>,
}

struct ReviewRow {
    id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
    total: String,
    /// Why it Needs Review. Empty if nothing was noted.
    note: String,
}

async fn show_import_page(
    corg: &Corg,
    signed_in_as: String,
    status: StatusCode,
    error: Option<Error>,
    in_trash: Option<i32>,
) -> Result<Response, WebError> {
    let template = ImportPage {
        signed_in_as,
        in_trash,
        enter_by_hand: matches!(error, Some(Error::Unreadable(_))),
        error: error.map(|error| error.to_string()),
        memberships: corg.memberships().await?,
        max_document_megabytes: MAX_DOCUMENT_BYTES / (1024 * 1024),
    };
    Ok(page(status, template))
}

async fn import_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    show_import_page(&corg, session.person.name, StatusCode::OK, None, None).await
}

/// Opens the purchase that was imported, or the one the document was
/// imported as before. If importing an Online Order again changed its
/// progress or found it different, a page says so first. A file that cannot
/// be imported stays on the page.
async fn import(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    form: Result<Multipart, MultipartRejection>,
) -> Result<Response, WebError> {
    let imported = match documents::upload_with_fields(form).await {
        Ok((upload, fields)) => match documents::membership_field(&fields) {
            Ok(membership) => {
                corg.import_document(&session.person, membership, &upload.name, upload.contents)
                    .await
            }
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    match imported {
        // Its purchase is in Trash: the person decides whether to restore it.
        Ok(import) if import.outcome == Outcome::InTrash => {
            let in_trash = Some(import.purchase.id);
            show_import_page(&corg, session.person.name, StatusCode::OK, None, in_trash).await
        }
        Ok(import) if import.changed.is_empty() && import.left_alone.is_empty() => {
            Ok(Redirect::to(&format!("/purchases/{}", import.purchase.id)).into_response())
        }
        Ok(import) => {
            let template = ImportedAgainPage {
                signed_in_as: session.person.name,
                id: import.purchase.id,
                order_number: import.purchase.order_number.unwrap_or_default(),
                changed: import.changed,
                left_alone: import.left_alone,
            };
            Ok(page(StatusCode::OK, template))
        }
        Err(error @ (Error::Invalid(_) | Error::DocumentTooLarge | Error::Unreadable(_))) => {
            let (status, _) = crate::http::describe(&error);
            show_import_page(&corg, session.person.name, status, Some(error), None).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn needs_review_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let purchases = corg.needs_review().await?.purchases;
    let purchases = purchases
        .into_iter()
        .map(|purchase| ReviewRow {
            id: purchase.id,
            purchased_on: purchase.purchased_on,
            bought: bought(purchase.warehouse, purchase.order_number),
            total: money::dollars(purchase.total_cents),
            note: purchase.review_note.unwrap_or_default(),
        })
        .collect();
    let template = NeedsReviewPage {
        signed_in_as: session.person.name,
        purchases,
    };
    Ok(page(StatusCode::OK, template))
}

async fn approve_purchase(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    corg.approve_purchase(id).await?;
    Ok(Redirect::to(&format!("/purchases/{id}")))
}
