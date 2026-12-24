mod api;
mod backups;
mod documents;
mod mcp;
mod session;
mod web;

use axum::{
    Router,
    extract::FromRef,
    http::{HeaderValue, StatusCode, header::CACHE_CONTROL},
    middleware::map_response,
    response::Response,
};

use crate::app::{Corg, Error};

#[derive(Clone, FromRef)]
struct AppState {
    corg: Corg,
    secure_cookies: bool,
}

/// Serves the HTTP API and the web pages. `secure_cookies` marks cookies as HTTPS-only.
pub fn router(corg: Corg, secure_cookies: bool) -> Router {
    Router::new()
        .nest("/api", api::router())
        .merge(web::router())
        .merge(mcp::router(corg.clone()))
        .layer(map_response(do_not_store))
        .merge(web::assets())
        .with_state(AppState {
            corg,
            secure_cookies,
        })
}

/// Keeps the household's data out of the browser's cache, where it would
/// outlive signing out.
async fn do_not_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The status and message that tell a person what went wrong.
fn describe(error: &Error) -> (StatusCode, String) {
    let status = match error {
        Error::AlreadySetUp
        | Error::NameTaken
        | Error::CannotRemoveYourself
        | Error::MembershipFull
        | Error::OrderAlreadyRecorded { .. }
        | Error::ConfirmedMatches { .. }
        | Error::OrderInTrash { .. }
        | Error::DocumentReadFrom(_)
        | Error::ReadAgainNotAccepted { .. }
        | Error::NoDocumentToReadAgain(_)
        | Error::RestoreOverData => StatusCode::CONFLICT,
        Error::NoSuchPerson | Error::NotFound(_) => StatusCode::NOT_FOUND,
        Error::OwnerOnly => StatusCode::FORBIDDEN,
        Error::NameMissing
        | Error::PasswordTooShort
        | Error::HouseholdNameTooLong
        | Error::Invalid(_)
        | Error::Unreadable(_)
        | Error::NotReadAgain(_)
        | Error::UnsupportedBackup { .. }
        | Error::DamagedBackup(_) => StatusCode::UNPROCESSABLE_ENTITY,
        Error::WrongCredentials | Error::NotSignedIn | Error::NotConnected(_) => {
            StatusCode::UNAUTHORIZED
        }
        Error::DocumentTooLarge | Error::BackupTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        Error::UnsupportedDocument => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        Error::Database(_) | Error::DocumentFolder(_) | Error::PasswordHash(_) | Error::Task(_) => {
            tracing::error!("{error}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "An error occurred. The server log has the details.".to_owned(),
            );
        }
    };
    (status, error.to_string())
}
