use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, products::CategoryDetails},
    db::category,
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/categories", get(categories).post(add_category))
        .route("/categories/{id}", patch(rename_category))
}

async fn categories(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<Vec<category::Model>>, ApiError> {
    Ok(Json(corg.categories().await?))
}

async fn add_category(
    State(corg): State<Corg>,
    _: SignedIn,
    Json(details): Json<CategoryDetails>,
) -> Result<(StatusCode, Json<category::Model>), ApiError> {
    Ok((StatusCode::CREATED, Json(corg.add_category(details).await?)))
}

async fn rename_category(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Json(details): Json<CategoryDetails>,
) -> Result<Json<category::Model>, ApiError> {
    Ok(Json(corg.rename_category(id, details).await?))
}
