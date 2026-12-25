use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch, put},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        memberships::{Membership, MembershipDetails},
    },
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/memberships", get(memberships).post(add_membership))
        .route("/memberships/{id}", patch(rename_membership))
        .route(
            "/memberships/{id}/cardholders/{person_id}",
            put(add_cardholder).delete(remove_cardholder),
        )
}

async fn memberships(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<Vec<Membership>>, ApiError> {
    Ok(Json(corg.memberships_with_cardholders().await?))
}

async fn add_membership(
    State(corg): State<Corg>,
    _: SignedIn,
    Json(details): Json<MembershipDetails>,
) -> Result<(StatusCode, Json<Membership>), ApiError> {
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
) -> Result<Json<Membership>, ApiError> {
    Ok(Json(corg.rename_membership(id, details).await?))
}

async fn add_cardholder(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, person_id)): Path<(i32, i32)>,
) -> Result<Json<Membership>, ApiError> {
    Ok(Json(corg.add_cardholder(id, person_id).await?))
}

async fn remove_cardholder(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, person_id)): Path<(i32, i32)>,
) -> Result<StatusCode, ApiError> {
    corg.remove_cardholder(id, person_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
