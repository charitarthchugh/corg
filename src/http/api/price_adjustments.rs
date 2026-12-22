use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{post, put},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, price_adjustments::PriceAdjustmentDetails, purchases::Purchase},
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/purchases/{id}/lines/{line_id}/price-adjustments",
            post(record_price_adjustment),
        )
        .route(
            "/purchases/{id}/lines/{line_id}/price-adjustments/{adjustment_id}",
            put(correct_price_adjustment).delete(remove_price_adjustment),
        )
}

async fn record_price_adjustment(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
    Json(details): Json<PriceAdjustmentDetails>,
) -> Result<(StatusCode, Json<Purchase>), ApiError> {
    let purchase = corg.record_price_adjustment(id, line_id, details).await?;
    Ok((StatusCode::CREATED, Json(purchase)))
}

async fn correct_price_adjustment(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, line_id, adjustment_id)): Path<(i32, i32, i32)>,
    Json(details): Json<PriceAdjustmentDetails>,
) -> Result<Json<Purchase>, ApiError> {
    let purchase = corg
        .correct_price_adjustment(id, line_id, adjustment_id, details)
        .await?;
    Ok(Json(purchase))
}

async fn remove_price_adjustment(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, line_id, adjustment_id)): Path<(i32, i32, i32)>,
) -> Result<Json<Purchase>, ApiError> {
    let purchase = corg
        .remove_price_adjustment(id, line_id, adjustment_id)
        .await?;
    Ok(Json(purchase))
}
