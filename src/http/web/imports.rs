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

use super::{Shell, SignedIn, WebError, page, purchases::bought};
use crate::{
    app::{
        Corg, Error,
        documents::MAX_DOCUMENT_MEGABYTES,
        imports::{Imported, Outcome},
    },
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
        .route("/returns/{id}/approve", post(approve_return))
}

#[derive(Template)]
#[template(path = "import.html")]
struct ImportPage {
    shell: Shell,
    error: Option<String>,
    /// Whether the error is about a document that Corg cannot read, which
    /// a person can enter by hand instead.
    enter_by_hand: bool,
    /// The purchase or return in Trash that the document was imported as
    /// before.
    in_trash: Option<InTrash>,
    memberships: Vec<membership::Model>,
    max_document_megabytes: usize,
    /// Whether the photo-reading models are installed.
    can_read_photos: bool,
}

/// A purchase or a return in Trash, and where its restore is.
struct InTrash {
    /// "purchase" or "return".
    what: &'static str,
    /// The part of the path it is restored under.
    under: &'static str,
    id: i32,
}

/// What importing an Online Order again changed and what it left alone.
#[derive(Template)]
#[template(path = "imported_again.html")]
struct ImportedAgainPage {
    shell: Shell,
    id: i32,
    order_number: String,
    changed: Vec<String>,
    left_alone: Vec<String>,
}

#[derive(Template)]
#[template(path = "needs_review.html")]
struct NeedsReviewPage {
    shell: Shell,
    purchases: Vec<ReviewRow>,
    returns: Vec<ReturnReviewRow>,
}

struct ReturnReviewRow {
    id: i32,
    returned_on: String,
    membership: String,
    refund_total: String,
    /// Why it Needs Review. Empty if nothing was noted.
    note: String,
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
    shell: Shell,
    status: StatusCode,
    error: Option<Error>,
    in_trash: Option<InTrash>,
) -> Result<Response, WebError> {
    let template = ImportPage {
        shell,
        in_trash,
        enter_by_hand: matches!(error, Some(Error::Unreadable(_))),
        error: error.map(|error| error.to_string()),
        memberships: corg.memberships().await?,
        max_document_megabytes: MAX_DOCUMENT_MEGABYTES,
        can_read_photos: corg.can_read_photos(),
    };
    Ok(page(status, template))
}

async fn import_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    show_import_page(
        &corg,
        Shell::of(&session.person),
        StatusCode::OK,
        None,
        None,
    )
    .await
}

/// Opens the purchase or return that was imported, or the one the document
/// was imported as before. If importing an Online Order again changed its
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
        // What it was imported as is in Trash: the person decides whether
        // to restore it.
        Ok(import) if import.outcome == Outcome::InTrash => {
            let in_trash = Some(match import.imported {
                Imported::Purchase(purchase) => InTrash {
                    what: "purchase",
                    under: "purchases",
                    id: purchase.id,
                },
                Imported::Return(a_return) => InTrash {
                    what: "return",
                    under: "returns",
                    id: a_return.id,
                },
            });
            show_import_page(
                &corg,
                Shell::of(&session.person),
                StatusCode::OK,
                None,
                in_trash,
            )
            .await
        }
        Ok(import) => {
            let purchase = match import.imported {
                Imported::Purchase(purchase) => purchase,
                Imported::Return(a_return) => {
                    return Ok(Redirect::to(&format!("/returns/{}", a_return.id)).into_response());
                }
            };
            if import.changed.is_empty() && import.left_alone.is_empty() {
                return Ok(Redirect::to(&format!("/purchases/{}", purchase.id)).into_response());
            }
            let template = ImportedAgainPage {
                shell: Shell::of(&session.person),
                id: purchase.id,
                order_number: purchase.order_number.unwrap_or_default(),
                changed: import.changed,
                left_alone: import.left_alone,
            };
            Ok(page(StatusCode::OK, template))
        }
        Err(error @ (Error::Invalid(_) | Error::DocumentTooLarge | Error::Unreadable(_))) => {
            let (status, _) = crate::http::describe(&error);
            show_import_page(&corg, Shell::of(&session.person), status, Some(error), None).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn needs_review_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let needs_review = corg.needs_review().await?;
    let returns = needs_review.returns.into_iter();
    let returns = returns
        .map(|a_return| ReturnReviewRow {
            id: a_return.id,
            returned_on: a_return.returned_on,
            membership: a_return.membership.name,
            refund_total: money::dollars(a_return.refund_total_cents),
            note: a_return.review_note.unwrap_or_default(),
        })
        .collect();
    let purchases = needs_review
        .purchases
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
        shell: Shell::of(&session.person),
        purchases,
        returns,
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

async fn approve_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    corg.approve_return(id).await?;
    Ok(Redirect::to(&format!("/returns/{id}")))
}
