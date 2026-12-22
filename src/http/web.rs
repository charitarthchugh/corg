mod backups;
mod documents;
mod extension;
mod imports;
mod kept;
mod products;
mod purchases;
mod returns;
mod trash;

use askama::Template;
use axum::{
    Form, Router,
    extract::{FromRequestParts, Path, Query, State},
    http::{StatusCode, header::CONTENT_TYPE, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::CookieJar;
use serde::Deserialize;

use super::{
    AppState,
    session::{self, Session},
};
use crate::{
    app::{
        Corg, Credentials, Error, MAX_HOUSEHOLD_NAME_LENGTH, MIN_PASSWORD_LENGTH, Settings, SignIn,
    },
    db::person::{self, Role},
    money, photo_models,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/setup", get(setup_page).post(set_up))
        .route("/sign-in", get(sign_in_page).post(sign_in))
        .route("/sign-out", post(sign_out))
        .route("/people", get(people_page).post(add_member))
        .route("/people/{id}/remove", post(remove_person))
        .route("/settings", get(settings_page).post(change_settings))
        .merge(backups::router())
        .merge(documents::router())
        .merge(extension::router())
        .merge(imports::router())
        .route("/setup/photo-reading", get(setup_photo_reading_page))
        .route("/photo-models", get(photo_models_part))
        .route("/photo-models/download", post(download_photo_models))
        .merge(kept::router())
        .merge(products::router())
        .merge(purchases::router())
        .merge(returns::router())
        .merge(trash::router())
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
            "/static/corg.js",
            get((
                [(CONTENT_TYPE, "text/javascript")],
                include_str!("../../static/corg.js"),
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

/// What the shell around every signed-in page shows about the person: who
/// they are, and the destinations that only the Owner has.
struct Shell {
    signed_in_as: String,
    owner: bool,
}

impl Shell {
    fn of(person: &person::Model) -> Self {
        Self {
            signed_in_as: person.name.clone(),
            owner: person.role == Role::Owner,
        }
    }
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardPage {
    shell: Shell,
    household_name: String,
    /// Nothing is recorded yet, so the page leads to the first steps.
    fresh: bool,
    has_membership: bool,
    can_read_photos: bool,
    needs_review: u64,
    needs_review_note: String,
    unmatched: u64,
    unmatched_note: &'static str,
    /// Lines of Online Orders with something Ordered or Shipped.
    on_the_way: u64,
    on_the_way_note: String,
    price_paid_month: String,
    price_paid_month_note: &'static str,
    price_paid_year: String,
    price_paid_year_note: &'static str,
    refunds_month: String,
    refunds_year: String,
    adjustments_month: String,
    adjustments_year: String,
    kept_products: u64,
    kept_quantity: i64,
    recent_purchases: Vec<RecentPurchase>,
    recent_returns: Vec<RecentReturn>,
}

struct RecentPurchase {
    id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
    membership: String,
    total: String,
    needs_review: bool,
}

struct RecentReturn {
    id: i32,
    returned_on: String,
    membership: String,
    refund_total: String,
    needs_review: bool,
}

/// A count with its noun, such as `1 purchase` or `2 purchases`.
fn counted(count: u64, one: &str, several: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {several}"),
    }
}

#[derive(Template)]
#[template(path = "people.html")]
struct PeoplePage {
    shell: Shell,
    people: Vec<PersonRow>,
    error: Option<String>,
    name: String,
    min_password_length: usize,
}

struct PersonRow {
    id: i32,
    name: String,
    owner: bool,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    shell: Shell,
    error: Option<String>,
    household_name: String,
    max_household_name_length: usize,
    models: PhotoModels,
}

#[derive(Template)]
#[template(path = "setup_photo_reading.html")]
struct SetupPhotoReadingPage {
    models: PhotoModels,
}

/// The part of a page about the photo-reading models. It refreshes itself
/// during a download.
#[derive(Template)]
#[template(path = "photo_models.html")]
struct PhotoModelsPart {
    models: PhotoModels,
}

struct PhotoModels {
    installed: bool,
    downloading: bool,
    size: String,
    downloaded: String,
    percent: u64,
    error: Option<String>,
    /// The page this is part of, for the address to go back to.
    from: &'static str,
    in_setup: bool,
}

impl PhotoModels {
    fn new(status: photo_models::Status, origin: Origin) -> Self {
        Self {
            installed: status.state == photo_models::State::Installed,
            downloading: status.state == photo_models::State::Downloading,
            size: crate::size::readable(status.size_bytes),
            downloaded: crate::size::readable(status.downloaded_bytes),
            percent: (status.downloaded_bytes * 100)
                .checked_div(status.size_bytes)
                .unwrap_or(100),
            error: status.error,
            from: match origin {
                Origin::Setup => "setup",
                Origin::Settings => "settings",
            },
            in_setup: origin == Origin::Setup,
        }
    }
}

/// The page that shows the photo-reading models.
#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Origin {
    Setup,
    #[default]
    Settings,
}

impl Origin {
    fn path(self) -> &'static str {
        match self {
            Self::Setup => "/setup/photo-reading",
            Self::Settings => "/settings",
        }
    }
}

#[derive(Deserialize)]
struct FromPage {
    #[serde(default)]
    from: Origin,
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

/// Takes a person who has just signed in to `path`.
fn enter(sign_in: SignIn, secure_cookies: bool, path: &str) -> Response {
    let cookies = session::start(sign_in.token, secure_cookies);
    (cookies, Redirect::to(path)).into_response()
}

async fn home(State(corg): State<Corg>, SignedIn(session): SignedIn) -> Result<Response, WebError> {
    let dashboard = corg.dashboard().await?;
    let waiting = &dashboard.needs_review;
    let on_the_way = &dashboard.online_order_lines;
    let usd = |cents: i64| money::shown(money::dollars(cents));
    let template = DashboardPage {
        shell: Shell::of(&session.person),
        fresh: dashboard.purchases == 0 && dashboard.returns == 0,
        has_membership: dashboard.memberships > 0,
        can_read_photos: dashboard.can_read_photos,
        needs_review: waiting.purchases + waiting.returns,
        needs_review_note: match (waiting.purchases, waiting.returns) {
            (0, 0) => "Nothing to check".to_owned(),
            (purchases, returns) => format!(
                "{} and {}",
                counted(purchases, "purchase", "purchases"),
                counted(returns, "return", "returns")
            ),
        },
        unmatched: dashboard.unmatched_return_lines,
        unmatched_note: match dashboard.unmatched_return_lines {
            0 => "Every return line is matched",
            _ => "Waiting for a person to confirm",
        },
        on_the_way: on_the_way.ordered + on_the_way.shipped,
        on_the_way_note: format!(
            "{} Ordered, {} Shipped",
            on_the_way.ordered, on_the_way.shipped
        ),
        price_paid_month: usd(dashboard.price_paid.this_month_cents),
        price_paid_month_note: "By the date of the purchase",
        price_paid_year: usd(dashboard.price_paid.this_year_cents),
        price_paid_year_note: "Since 1 January",
        refunds_month: usd(dashboard.refunds.this_month_cents),
        refunds_year: usd(dashboard.refunds.this_year_cents),
        adjustments_month: usd(dashboard.price_adjustments.this_month_cents),
        adjustments_year: usd(dashboard.price_adjustments.this_year_cents),
        kept_products: dashboard.kept.products,
        kept_quantity: dashboard.kept.quantity,
        recent_purchases: dashboard
            .recent_purchases
            .into_iter()
            .map(|purchase| RecentPurchase {
                id: purchase.id,
                purchased_on: purchase.purchased_on,
                bought: purchases::bought(purchase.warehouse, purchase.order_number),
                membership: purchase.membership.name,
                total: usd(purchase.total_cents),
                needs_review: purchase.needs_review,
            })
            .collect(),
        recent_returns: dashboard
            .recent_returns
            .into_iter()
            .map(|a_return| RecentReturn {
                id: a_return.id,
                returned_on: a_return.returned_on,
                membership: a_return.membership.name,
                refund_total: usd(a_return.refund_total_cents),
                needs_review: a_return.needs_review,
            })
            .collect(),
        household_name: dashboard.household_name,
    };
    Ok(page(StatusCode::OK, template))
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
        Ok(sign_in) => Ok(enter(sign_in, state.secure_cookies, Origin::Setup.path())),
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
        Ok(sign_in) => Ok(enter(sign_in, state.secure_cookies, "/")),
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

/// The people page, with what went wrong and the name that was typed when
/// adding a Member did not work.
async fn people(
    corg: &Corg,
    owner: &person::Model,
    status: StatusCode,
    error: Option<String>,
    name: String,
) -> Result<Response, WebError> {
    let people = corg.people(owner).await?;
    let people = people.into_iter().map(|person| PersonRow {
        id: person.id,
        name: person.name,
        owner: person.role == Role::Owner,
    });
    let template = PeoplePage {
        shell: Shell::of(owner),
        people: people.collect(),
        error,
        name,
        min_password_length: MIN_PASSWORD_LENGTH,
    };
    Ok(page(status, template))
}

async fn people_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    people(&corg, &session.person, StatusCode::OK, None, String::new()).await
}

async fn add_member(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(member): Form<Credentials>,
) -> Result<Response, WebError> {
    let name = member.name.clone();
    match corg.add_member(&session.person, member).await {
        Ok(_) => Ok(Redirect::to("/people").into_response()),
        Err(error @ (Error::NameMissing | Error::PasswordTooShort | Error::NameTaken)) => {
            let (status, message) = super::describe(&error);
            people(&corg, &session.person, status, Some(message), name).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn remove_person(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Redirect, WebError> {
    corg.remove_person(&session.person, id).await?;
    Ok(Redirect::to("/people"))
}

async fn settings_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let settings = corg.settings(&session.person).await?;
    let template = SettingsPage {
        shell: Shell::of(&session.person),
        error: None,
        household_name: settings.household_name,
        max_household_name_length: MAX_HOUSEHOLD_NAME_LENGTH,
        models: PhotoModels::new(corg.photo_models(&session.person)?, Origin::Settings),
    };
    Ok(page(StatusCode::OK, template))
}

async fn change_settings(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(settings): Form<Settings>,
) -> Result<Response, WebError> {
    let household_name = settings.household_name.clone();
    match corg.change_settings(&session.person, settings).await {
        Ok(_) => Ok(Redirect::to("/settings").into_response()),
        Err(error @ Error::HouseholdNameTooLong) => {
            let (status, message) = super::describe(&error);
            let template = SettingsPage {
                shell: Shell::of(&session.person),
                error: Some(message),
                household_name,
                max_household_name_length: MAX_HOUSEHOLD_NAME_LENGTH,
                models: PhotoModels::new(corg.photo_models(&session.person)?, Origin::Settings),
            };
            Ok(page(status, template))
        }
        Err(error) => Err(error.into()),
    }
}

/// The last step of setup, which the Owner can skip.
async fn setup_photo_reading_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let status = corg.photo_models(&session.person)?;
    let models = PhotoModels::new(status, Origin::Setup);
    Ok(page(StatusCode::OK, SetupPhotoReadingPage { models }))
}

async fn photo_models_part(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Query(FromPage { from }): Query<FromPage>,
) -> Result<Response, WebError> {
    let models = PhotoModels::new(corg.photo_models(&session.person)?, from);
    Ok(page(StatusCode::OK, PhotoModelsPart { models }))
}

async fn download_photo_models(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(FromPage { from }): Form<FromPage>,
) -> Result<Redirect, WebError> {
    corg.download_photo_models(&session.person)?;
    Ok(Redirect::to(from.path()))
}
