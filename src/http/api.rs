mod memberships;
mod purchases;

use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::CookieJar;
use serde::Serialize;
use serde_json::json;

use super::{
    AppState,
    session::{self, Session},
};
use crate::{
    app::{Corg, Credentials, Error},
    db::person::{self, Role},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/setup", get(setup_status).post(set_up))
        .route("/session", post(sign_in).delete(sign_out))
        .route("/me", get(me))
        .merge(memberships::router())
        .merge(purchases::router())
}

/// Refuses a request unless a person is signed in.
struct SignedIn(Session);

impl FromRequestParts<AppState> for SignedIn {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(Session::from_parts(parts, state).await?))
    }
}

#[derive(Serialize)]
struct SetupStatus {
    needed: bool,
}

#[derive(Serialize)]
struct Person {
    name: String,
    role: Role,
}

impl From<person::Model> for Person {
    fn from(person: person::Model) -> Self {
        Self {
            name: person.name,
            role: person.role,
        }
    }
}

async fn setup_status(State(corg): State<Corg>) -> Result<Json<SetupStatus>, ApiError> {
    Ok(Json(SetupStatus {
        needed: corg.needs_setup().await?,
    }))
}

async fn set_up(
    State(state): State<AppState>,
    Json(owner): Json<Credentials>,
) -> Result<(StatusCode, CookieJar, Json<Person>), ApiError> {
    let sign_in = state.corg.set_up(owner).await?;
    Ok((
        StatusCode::CREATED,
        session::start(sign_in.token, state.secure_cookies),
        Json(sign_in.person.into()),
    ))
}

async fn sign_in(
    State(state): State<AppState>,
    Json(credentials): Json<Credentials>,
) -> Result<(CookieJar, Json<Person>), ApiError> {
    let sign_in = state.corg.sign_in(credentials).await?;
    Ok((
        session::start(sign_in.token, state.secure_cookies),
        Json(sign_in.person.into()),
    ))
}

async fn sign_out(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    jar: CookieJar,
) -> Result<(StatusCode, CookieJar), ApiError> {
    corg.sign_out(&session.token).await?;
    Ok((StatusCode::NO_CONTENT, session::end(jar)))
}

async fn me(SignedIn(session): SignedIn) -> Json<Person> {
    Json(session.person.into())
}

struct ApiError(Error);

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = super::describe(&self.0);
        (status, Json(json!({ "error": message }))).into_response()
    }
}
