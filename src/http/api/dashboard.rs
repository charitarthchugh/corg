use axum::{Json, Router, extract::State, routing::get};

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, dashboard::Dashboard},
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new().route("/dashboard", get(dashboard))
}

async fn dashboard(State(corg): State<Corg>, _: SignedIn) -> Result<Json<Dashboard>, ApiError> {
    Ok(Json(corg.dashboard().await?))
}
