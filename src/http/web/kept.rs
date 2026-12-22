use askama::Template;
use axum::{Router, extract::State, http::StatusCode, response::Response, routing::get};

use super::{SignedIn, WebError, page};
use crate::{app::Corg, http::AppState};

pub fn router() -> Router<AppState> {
    Router::new().route("/kept", get(kept_page))
}

#[derive(Template)]
#[template(path = "kept.html")]
struct KeptPage {
    signed_in_as: String,
    products: Vec<KeptProductPart>,
}

struct KeptProductPart {
    id: i32,
    name: String,
    kept_quantity: i64,
    lines: Vec<KeptLineRow>,
}

struct KeptLineRow {
    purchase_id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
    quantity: i32,
    kept_quantity: i32,
}

async fn kept_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let products = corg
        .kept()
        .await?
        .into_iter()
        .map(|kept| KeptProductPart {
            id: kept.product.id,
            name: kept.product.name,
            kept_quantity: kept.kept_quantity,
            lines: kept
                .purchase_lines
                .into_iter()
                .map(|line| KeptLineRow {
                    purchase_id: line.purchase.id,
                    purchased_on: line.purchase.purchased_on,
                    bought: super::purchases::bought(
                        line.purchase.warehouse,
                        line.purchase.order_number,
                    ),
                    quantity: line.quantity,
                    kept_quantity: line.kept_quantity,
                })
                .collect(),
        })
        .collect();
    let template = KeptPage {
        signed_in_as: session.person.name,
        products,
    };
    Ok(page(StatusCode::OK, template))
}
