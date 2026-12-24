use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::post,
};
use serde::Deserialize;

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, purchases::Purchase, returns::Return},
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/purchases/{id}/read-again", post(read_purchase_again))
        .route("/returns/{id}/read-again", post(read_return_again))
}

#[derive(Deserialize)]
struct Accept {
    /// Says to go on although the new reading replaces what is recorded.
    #[serde(default)]
    accept: bool,
}

async fn read_purchase_again(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Query(Accept { accept }): Query<Accept>,
) -> Result<Json<Purchase>, ApiError> {
    Ok(Json(corg.read_purchase_again(id, accept).await?))
}

async fn read_return_again(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Query(Accept { accept }): Query<Accept>,
) -> Result<Json<Return>, ApiError> {
    Ok(Json(corg.read_return_again(id, accept).await?))
}
