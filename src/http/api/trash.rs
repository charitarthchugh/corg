use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{delete, get, post},
};
use serde::Deserialize;

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        trash::{DeletedPurchase, DeletedReturn, RestoredPurchase, RestoredReturn, Trash},
    },
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/purchases/{id}", delete(delete_purchase))
        .route("/returns/{id}", delete(delete_return))
        .route("/trash", get(trash))
        .route("/trash/purchases/{id}/restore", post(restore_purchase))
        .route("/trash/returns/{id}/restore", post(restore_return))
}

#[derive(Deserialize)]
struct Unmatch {
    /// Says to go on although return lines become Unmatched.
    #[serde(default)]
    unmatch: bool,
}

async fn delete_purchase(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Query(Unmatch { unmatch }): Query<Unmatch>,
) -> Result<Json<DeletedPurchase>, ApiError> {
    Ok(Json(corg.delete_purchase(id, unmatch).await?))
}

async fn delete_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<DeletedReturn>, ApiError> {
    Ok(Json(corg.delete_return(id).await?))
}

async fn trash(State(corg): State<Corg>, _: SignedIn) -> Result<Json<Trash>, ApiError> {
    Ok(Json(corg.trash().await?))
}

async fn restore_purchase(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<RestoredPurchase>, ApiError> {
    Ok(Json(corg.restore_purchase(id).await?))
}

async fn restore_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<RestoredReturn>, ApiError> {
    Ok(Json(corg.restore_return(id).await?))
}
