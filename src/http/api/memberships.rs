use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, memberships::MembershipDetails},
    db::membership,
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/memberships", get(memberships).post(add_membership))
        .route("/memberships/{id}", patch(rename_membership))
}

async fn memberships(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<Vec<membership::Model>>, ApiError> {
    Ok(Json(corg.memberships().await?))
}

async fn add_membership(
    State(corg): State<Corg>,
    _: SignedIn,
    Json(details): Json<MembershipDetails>,
) -> Result<(StatusCode, Json<membership::Model>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(corg.add_membership(details).await?),
    ))
}

async fn rename_membership(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Json(details): Json<MembershipDetails>,
) -> Result<Json<membership::Model>, ApiError> {
    Ok(Json(corg.rename_membership(id, details).await?))
}
