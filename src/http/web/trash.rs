use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;

use super::{SignedIn, WebError, page, purchases::bought};
use crate::{
    app::{
        Corg, Error,
        trash::{MatchNotRestored, TIME_IN_TRASH},
    },
    http::AppState,
    money,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/trash", get(trash_page))
        .route("/purchases/{id}/delete", post(delete_purchase))
        .route("/returns/{id}/delete", post(delete_return))
        .route("/trash/purchases/{id}/restore", post(restore_purchase))
        .route("/trash/returns/{id}/restore", post(restore_return))
}

#[derive(Template)]
#[template(path = "trash.html")]
struct TrashPage {
    signed_in_as: String,
    days_in_trash: i64,
    purchases: Vec<PurchaseRow>,
    returns: Vec<ReturnRow>,
}

struct PurchaseRow {
    id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
    total: String,
    permanently_removed_at: String,
}

struct ReturnRow {
    id: i32,
    returned_on: String,
    membership: String,
    refund_total: String,
    permanently_removed_at: String,
}

/// Asks a person to confirm deleting a purchase that return lines are
/// matched to.
#[derive(Template)]
#[template(path = "delete_purchase.html")]
struct DeletePurchasePage {
    signed_in_as: String,
    id: i32,
    error: Option<String>,
}

/// Says which return lines stay Unmatched after a restore.
#[derive(Template)]
#[template(path = "restored.html")]
struct RestoredPage {
    signed_in_as: String,
    /// The page of what was restored.
    path: String,
    not_restored: Vec<NotRestoredRow>,
}

struct NotRestoredRow {
    return_id: i32,
    product_name: String,
    quantity: i32,
    reason: String,
}

fn moment(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d %H:%M UTC").to_string()
}

async fn trash_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let trash = corg.trash().await?;
    let purchases = trash
        .purchases
        .into_iter()
        .map(|deleted| PurchaseRow {
            id: deleted.purchase.id,
            purchased_on: deleted.purchase.purchased_on,
            bought: bought(deleted.purchase.warehouse, deleted.purchase.order_number),
            total: money::dollars(deleted.purchase.total_cents),
            permanently_removed_at: moment(deleted.permanently_removed_at),
        })
        .collect();
    let returns = trash
        .returns
        .into_iter()
        .map(|deleted| ReturnRow {
            id: deleted.a_return.id,
            returned_on: deleted.a_return.returned_on,
            membership: deleted.a_return.membership.name,
            refund_total: money::dollars(deleted.a_return.refund_total_cents),
            permanently_removed_at: moment(deleted.permanently_removed_at),
        })
        .collect();
    let template = TrashPage {
        signed_in_as: session.person.name,
        days_in_trash: TIME_IN_TRASH.num_days(),
        purchases,
        returns,
    };
    Ok(page(StatusCode::OK, template))
}

#[derive(Deserialize)]
struct Unmatch {
    /// Sent by the page that warned that return lines become Unmatched.
    #[serde(default)]
    unmatch: bool,
}

async fn delete_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(Unmatch { unmatch }): Form<Unmatch>,
) -> Result<Response, WebError> {
    match corg.delete_purchase(id, unmatch).await {
        Ok(_) => Ok(Redirect::to("/trash").into_response()),
        Err(error @ Error::ConfirmedMatches { .. }) => {
            let (status, message) = crate::http::describe(&error);
            let template = DeletePurchasePage {
                signed_in_as: session.person.name,
                id,
                error: Some(message),
            };
            Ok(page(status, template))
        }
        Err(error) => Err(error.into()),
    }
}

async fn delete_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    corg.delete_return(id).await?;
    Ok(Redirect::to("/trash"))
}

/// Opens what was restored, unless there are matches to tell about first.
fn restored(signed_in_as: String, path: String, not_restored: Vec<MatchNotRestored>) -> Response {
    if not_restored.is_empty() {
        return Redirect::to(&path).into_response();
    }
    let not_restored = not_restored
        .into_iter()
        .map(|line| NotRestoredRow {
            return_id: line.return_id,
            product_name: line.product.name,
            quantity: line.quantity,
            reason: line.reason,
        })
        .collect();
    let template = RestoredPage {
        signed_in_as,
        path,
        not_restored,
    };
    page(StatusCode::OK, template)
}

async fn restore_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let back = corg.restore_purchase(id).await?;
    let path = format!("/purchases/{id}");
    Ok(restored(
        session.person.name,
        path,
        back.matches_not_restored,
    ))
}

async fn restore_return(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let back = corg.restore_return(id).await?;
    let path = format!("/returns/{id}");
    Ok(restored(
        session.person.name,
        path,
        back.matches_not_restored,
    ))
}
