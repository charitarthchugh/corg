mod purchases;

use askama::Template;
use axum::{
    Form, Router,
    extract::{FromRequestParts, State},
    http::{StatusCode, header::CONTENT_TYPE, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::CookieJar;

use super::{
    AppState,
    session::{self, Session},
};
use crate::app::{Corg, Credentials, Error, MIN_PASSWORD_LENGTH, SignIn};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/setup", get(setup_page).post(set_up))
        .route("/sign-in", get(sign_in_page).post(sign_in))
        .route("/sign-out", post(sign_out))
        .merge(purchases::router())
}

pub fn assets() -> Router<AppState> {
    Router::new()
        .route(
            "/static/corg.css",
            get((
                [(CONTENT_TYPE, "text/css")],
                include_str!("../../static/corg.css"),
            )),
        )
        .route(
            "/static/htmx.min.js",
            get((
                [(CONTENT_TYPE, "text/javascript")],
                include_str!("../../static/htmx.min.js"),
            )),
        )
}

#[derive(Template)]
#[template(path = "setup.html")]
struct SetupPage {
    error: Option<String>,
    name: String,
    min_password_length: usize,
}

#[derive(Template)]
#[template(path = "sign_in.html")]
struct SignInPage {
    error: Option<String>,
    name: String,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    name: String,
}

#[derive(Template)]
#[template(path = "refusal.html")]
struct RefusalPage {
    message: String,
}

fn page(status: StatusCode, template: impl Template) -> Response {
    match template.render() {
        Ok(html) => (status, Html(html)).into_response(),
        Err(error) => {
            tracing::error!("could not render a page: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

struct WebError(Error);

impl From<Error> for WebError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        if let Error::NotSignedIn = self.0 {
            return Redirect::to("/sign-in").into_response();
        }
        let (status, message) = super::describe(&self.0);
        page(status, RefusalPage { message })
    }
}

/// Sends anyone who is not signed in to the sign-in page.
struct SignedIn(Session);

impl FromRequestParts<AppState> for SignedIn {
    type Rejection = WebError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(Session::from_parts(parts, state).await?))
    }
}

/// Takes a person who has just signed in to the home page.
fn enter(sign_in: SignIn, secure_cookies: bool) -> Response {
    let cookies = session::start(sign_in.token, secure_cookies);
    (cookies, Redirect::to("/")).into_response()
}

async fn home(SignedIn(session): SignedIn) -> Response {
    let name = session.person.name;
    page(StatusCode::OK, HomePage { name })
}

async fn setup_page(State(corg): State<Corg>) -> Result<Response, WebError> {
    if !corg.needs_setup().await? {
        return Ok(Redirect::to("/sign-in").into_response());
    }
    let template = SetupPage {
        error: None,
        name: String::new(),
        min_password_length: MIN_PASSWORD_LENGTH,
    };
    Ok(page(StatusCode::OK, template))
}

async fn set_up(
    State(state): State<AppState>,
    Form(owner): Form<Credentials>,
) -> Result<Response, WebError> {
    let name = owner.name.clone();
    match state.corg.set_up(owner).await {
        Ok(sign_in) => Ok(enter(sign_in, state.secure_cookies)),
        Err(error @ (Error::NameMissing | Error::PasswordTooShort)) => {
            let (status, message) = super::describe(&error);
            let template = SetupPage {
                error: Some(message),
                name,
                min_password_length: MIN_PASSWORD_LENGTH,
            };
            Ok(page(status, template))
        }
        Err(error) => Err(error.into()),
    }
}

/// Leads to setup while the installation has no Owner to sign in.
async fn sign_in_page(State(corg): State<Corg>) -> Result<Response, WebError> {
    if corg.needs_setup().await? {
        return Ok(Redirect::to("/setup").into_response());
    }
    let template = SignInPage {
        error: None,
        name: String::new(),
    };
    Ok(page(StatusCode::OK, template))
}

async fn sign_in(
    State(state): State<AppState>,
    Form(credentials): Form<Credentials>,
) -> Result<Response, WebError> {
    let name = credentials.name.clone();
    match state.corg.sign_in(credentials).await {
        Ok(sign_in) => Ok(enter(sign_in, state.secure_cookies)),
        Err(error @ Error::WrongCredentials) => {
            let (status, message) = super::describe(&error);
            let error = Some(message);
            Ok(page(status, SignInPage { error, name }))
        }
        Err(error) => Err(error.into()),
    }
}

async fn sign_out(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    jar: CookieJar,
) -> Result<(CookieJar, Redirect), WebError> {
    corg.sign_out(&session.token).await?;
    Ok((session::end(jar), Redirect::to("/sign-in")))
}
