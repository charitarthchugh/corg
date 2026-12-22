use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{post, put},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        online_orders::{OnlineOrderDetails, Progress},
        purchases::Purchase,
    },
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/online-orders", post(record_online_order))
        .route("/online-orders/{id}", put(correct_online_order))
        .route(
            "/purchases/{id}/lines/{line_id}/progress",
            put(change_progress),
        )
}

async fn record_online_order(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(details): Json<OnlineOrderDetails>,
) -> Result<(StatusCode, Json<Purchase>), ApiError> {
    let purchase = corg.record_online_order(&session.person, details).await?;
    Ok((StatusCode::CREATED, Json(purchase)))
}

async fn correct_online_order(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Json(details): Json<OnlineOrderDetails>,
) -> Result<Json<Purchase>, ApiError> {
    Ok(Json(corg.correct_online_order(id, details).await?))
}

async fn change_progress(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
    Json(progress): Json<Progress>,
) -> Result<Json<Purchase>, ApiError> {
    Ok(Json(corg.change_progress(id, line_id, progress).await?))
}
