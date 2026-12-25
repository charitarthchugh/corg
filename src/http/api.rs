mod backups;
mod categories;
mod connections;
mod dashboard;
mod documents;
pub(super) mod imports;
mod kept;
mod memberships;
mod online_orders;
mod price_adjustments;
mod purchases;
mod read_again;
mod returns;
mod trash;

use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use axum_extra::extract::cookie::CookieJar;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    AppState,
    session::{self, Session},
};
use crate::{
    app::{Corg, Credentials, Error, Settings},
    db::person::{self, Role},
    photo_models,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/setup", get(setup_status).post(set_up))
        .route("/session", post(sign_in).delete(sign_out))
        .route("/me", get(me))
        .route("/people", get(people).post(add_member))
        .route("/people/{id}", delete(remove_person))
        .route("/settings", get(settings).put(change_settings))
        .route("/photo-models", get(photo_models))
        .route("/photo-models/download", post(download_photo_models))
        .merge(backups::router())
        .merge(categories::router())
        .merge(connections::router())
        .merge(dashboard::router())
        .merge(documents::router())
        .merge(imports::router())
        .merge(kept::router())
        .merge(memberships::router())
        .merge(online_orders::router())
        .merge(price_adjustments::router())
        .merge(purchases::router())
        .merge(read_again::router())
        .merge(returns::router())
        .merge(trash::router())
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

/// A person as the Owner sees them when managing the household.
#[derive(Serialize)]
struct HouseholdPerson {
    id: i32,
    name: String,
    role: Role,
}

impl From<person::Model> for HouseholdPerson {
    fn from(person: person::Model) -> Self {
        Self {
            id: person.id,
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

async fn people(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<Vec<HouseholdPerson>>, ApiError> {
    let people = corg.people(&session.person).await?;
    Ok(Json(people.into_iter().map(Into::into).collect()))
}

async fn add_member(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(member): Json<Credentials>,
) -> Result<(StatusCode, Json<HouseholdPerson>), ApiError> {
    let member = corg.add_member(&session.person, member).await?;
    Ok((StatusCode::CREATED, Json(member.into())))
}

async fn remove_person(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<StatusCode, ApiError> {
    corg.remove_person(&session.person, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn settings(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<Settings>, ApiError> {
    Ok(Json(corg.settings(&session.person).await?))
}

async fn change_settings(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Json(settings): Json<Settings>,
) -> Result<Json<Settings>, ApiError> {
    Ok(Json(corg.change_settings(&session.person, settings).await?))
}

async fn photo_models(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Json<photo_models::Status>, ApiError> {
    Ok(Json(corg.photo_models(&session.person)?))
}

async fn download_photo_models(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<(StatusCode, Json<photo_models::Status>), ApiError> {
    let status = corg.download_photo_models(&session.person)?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

pub(super) struct ApiError(Error);

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, body) = refusal(&self.0);
        (status, Json(body)).into_response()
    }
}

/// The status and the body that tell a client what went wrong, and how to
/// go on where there is a way. A tool of the MCP server refuses with the
/// same body.
pub(super) fn refusal(error: &Error) -> (StatusCode, Value) {
    let (status, message) = super::describe(error);
    let mut body = json!({ "error": message });
    if let Error::OrderAlreadyRecorded { purchase_id, .. } = error {
        // Where to find the purchase that already has the order number.
        body["purchase"] = json!({ "id": purchase_id });
    }
    if let Error::ConfirmedMatches { return_lines } = error {
        // How many return lines become Unmatched, and how to go on.
        body["confirmed_return_lines"] = json!(return_lines);
        body["delete_anyway"] = json!("?unmatch=true");
    }
    if let Error::ReadAgainNotAccepted {
        confirmed_matches,
        matches_of_returns_in_trash,
        matches_of_purchases_in_trash,
        price_adjustments,
        ..
    } = error
    {
        // What will go, and how to accept that.
        body["confirmed_matches"] = json!(confirmed_matches);
        if let Some(matches_of_returns_in_trash) = matches_of_returns_in_trash {
            body["matches_of_returns_in_trash"] = json!(matches_of_returns_in_trash);
        }
        if let Some(matches_of_purchases_in_trash) = matches_of_purchases_in_trash {
            body["matches_of_purchases_in_trash"] = json!(matches_of_purchases_in_trash);
        }
        if let Some(price_adjustments) = price_adjustments {
            body["price_adjustments"] = json!(price_adjustments);
        }
        body["read_again_anyway"] = json!("?accept=true");
    }
    if let Error::OrderInTrash { purchase_id, .. } = error {
        body["restore"] = json!(format!("/api/trash/purchases/{purchase_id}/restore"));
    }
    if let Error::Unreadable(_) = error {
        // The page where the purchase can be entered by hand.
        body["enter_by_hand"] = json!("/purchases/new");
    }
    (status, body)
}
