use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};

use super::{ApiError, SignedIn};
use crate::{
    app::{
        Corg,
        returns::{ChosenPurchaseLine, Return, ReturnDetails, ReturnSummary, UnmatchedReturnLine},
    },
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/returns", get(returns).post(record_return))
        .route("/returns/{id}", get(a_return).put(correct_return))
        .route(
            "/returns/{id}/lines/{line_id}/match",
            put(confirm_match).delete(undo_match),
        )
        .route("/return-lines/unmatched", get(unmatched_return_lines))
}

async fn returns(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<Vec<ReturnSummary>>, ApiError> {
    Ok(Json(corg.returns().await?))
}

async fn record_return(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(details): Json<ReturnDetails>,
) -> Result<(StatusCode, Json<Return>), ApiError> {
    let recorded = corg.record_return(&session.person, details).await?;
    Ok((StatusCode::CREATED, Json(recorded)))
}

async fn a_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
) -> Result<Json<Return>, ApiError> {
    Ok(Json(corg.a_return(id).await?))
}

async fn correct_return(
    State(corg): State<Corg>,
    _: SignedIn,
    Path(id): Path<i32>,
    Json(details): Json<ReturnDetails>,
) -> Result<Json<Return>, ApiError> {
    Ok(Json(corg.correct_return(id, details).await?))
}

async fn unmatched_return_lines(
    State(corg): State<Corg>,
    _: SignedIn,
) -> Result<Json<Vec<UnmatchedReturnLine>>, ApiError> {
    Ok(Json(corg.unmatched_return_lines().await?))
}

async fn confirm_match(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
    Json(chosen): Json<ChosenPurchaseLine>,
) -> Result<Json<Return>, ApiError> {
    let matched = corg
        .confirm_match(&session.person, id, line_id, chosen)
        .await?;
    Ok(Json(matched))
}

async fn undo_match(
    State(corg): State<Corg>,
    _: SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
) -> Result<Json<Return>, ApiError> {
    Ok(Json(corg.undo_match(id, line_id).await?))
}
