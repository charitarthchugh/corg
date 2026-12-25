use axum::http::{HeaderMap, header::AUTHORIZATION, request::Parts};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};

use super::AppState;
use crate::{
    app::{Error, SESSION_LENGTH},
    db::person,
};

const COOKIE: &str = "corg_session";

/// The person who sent a request, and the token they are signed in with.
pub struct Session {
    pub person: person::Model,
    pub token: String,
}

impl Session {
    pub async fn from_parts(parts: &Parts, state: &AppState) -> Result<Self, Error> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(COOKIE)
            .ok_or(Error::NotSignedIn)?
            .value()
            .to_owned();
        let person = state.corg.signed_in_person(&token).await?;
        Ok(Self { person, token })
    }
}

/// The connection code that a request carries as a Bearer credential, if it
/// carries one.
pub fn connection_code(headers: &HeaderMap) -> Option<&str> {
    let credential = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, code) = credential.split_once(' ')?;
    scheme.eq_ignore_ascii_case("Bearer").then(|| code.trim())
}

/// Browsers do not send a `SameSite=Lax` cookie with another site's POST or
/// DELETE, so other sites cannot act as the person signed in.
pub fn start(token: String, secure: bool) -> CookieJar {
    CookieJar::new().add(
        Cookie::build((COOKIE, token))
            .path("/")
            .http_only(true)
            .same_site(SameSite::Lax)
            .secure(secure)
            .max_age(time::Duration::seconds(SESSION_LENGTH.num_seconds())),
    )
}

pub fn end(jar: CookieJar) -> CookieJar {
    jar.remove(Cookie::build(COOKIE).path("/"))
}
