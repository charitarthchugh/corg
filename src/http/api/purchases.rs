use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        products::ProductChanges,
        purchases::{
            ProductHistory, Purchase, PurchaseSummary, WarehouseChoices, WarehousePurchaseDetails,
        },
    },
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/purchases", get(purchases).post(record_purchase))
        .route("/purchases/{id}", get(purchase).put(correct_purchase))
        .route("/products/{id}", get(product).patch(change_product))
        .route("/warehouses", get(warehouses))
}

async fn warehouses(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<WarehouseChoices>, ApiError> {
    Ok(Json(corg.warehouse_choices().await?))
}

async fn purchases(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<Vec<PurchaseSummary>>, ApiError> {
    Ok(Json(corg.purchases().await?))
}

async fn record_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(details): Json<WarehousePurchaseDetails>,
) -> Result<(StatusCode, Json<Purchase>), ApiError> {
    let purchase = corg
        .record_warehouse_purchase(&session.person, details)
        .await?;
    Ok((StatusCode::CREATED, Json(purchase)))
}

async fn purchase(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<Purchase>, ApiError> {
    Ok(Json(corg.purchase(id).await?))
}

async fn correct_purchase(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Json(details): Json<WarehousePurchaseDetails>,
) -> Result<Json<Purchase>, ApiError> {
    Ok(Json(corg.correct_purchase(id, details).await?))
}

async fn product(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<ProductHistory>, ApiError> {
    Ok(Json(corg.product(id).await?))
}

async fn change_product(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Json(changes): Json<ProductChanges>,
) -> Result<Json<ProductHistory>, ApiError> {
    Ok(Json(corg.change_product(id, changes).await?))
}
