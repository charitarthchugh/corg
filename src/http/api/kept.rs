use axum::{Json, Router, extract::State, routing::get};

use super::{ApiError, SignedIn};
use crate::{
    app::{Corg, kept::KeptProduct},
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new().route("/kept", get(kept))
}

async fn kept(State(corg): State<Corg>, _: SignedIn) -> Result<Json<Vec<KeptProduct>>, ApiError> {
    Ok(Json(corg.kept().await?))
}
