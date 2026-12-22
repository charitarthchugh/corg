use std::fs;

use chrono::TimeDelta;
use reqwest::header::{COOKIE, SET_COOKIE};
use serde_json::{Value, json};

use crate::support::{Installation, NAME, PASSWORD};

#[tokio::test]
async fn completing_setup_signs_the_owner_in() {
    let installation = Installation::new().await;
    let owner = installation.visitor();

    owner.set_up(NAME, PASSWORD).await;

    assert_eq!(
        owner.get_json("/api/me").await,
        json!({ "name": NAME, "role": "owner" })
    );
}

#[tokio::test]
async fn the_owner_can_sign_in_and_out_and_back_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.visitor();

    assert_eq!(owner.sign_in(NAME, PASSWORD).await.status(), 200);
    assert_eq!(owner.get_json("/api/me").await["name"], NAME);

    let signed_out = owner.delete("/api/session").send().await.unwrap();
    assert_eq!(signed_out.status(), 204);
    assert_eq!(owner.get("/api/me").send().await.unwrap().status(), 401);

    assert_eq!(owner.sign_in(NAME, PASSWORD).await.status(), 200);
    assert_eq!(owner.get_json("/api/me").await["name"], NAME);
}

#[tokio::test]
async fn wrong_credentials_are_refused_without_saying_which_part_was_wrong() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();

    let wrong_name = visitor.sign_in("Nobody", PASSWORD).await;
    let wrong_password = visitor.sign_in(NAME, "wrong password").await;

    assert_eq!(wrong_name.status(), 401);
    assert_eq!(wrong_password.status(), 401);
    assert_eq!(
        wrong_name.json::<Value>().await.unwrap(),
        wrong_password.json::<Value>().await.unwrap()
    );
}

#[tokio::test]
async fn endpoints_for_signed_in_people_refuse_everyone_else() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();

    for request in [visitor.get("/api/me"), visitor.delete("/api/session")] {
        let forged = request
            .try_clone()
            .unwrap()
            .header(COOKIE, "corg_session=made-up");
        assert_eq!(request.send().await.unwrap().status(), 401);
        assert_eq!(forged.send().await.unwrap().status(), 401);
    }
}

#[tokio::test]
async fn a_session_ends_after_30_days() {
    let installation = Installation::with_owner().await;
    let owner = installation.visitor();
    owner.sign_in(NAME, PASSWORD).await;

    installation.pass(TimeDelta::days(30) - TimeDelta::seconds(1));
    assert_eq!(owner.get("/api/me").send().await.unwrap().status(), 200);

    installation.pass(TimeDelta::seconds(1));
    assert_eq!(owner.get("/api/me").send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn a_copied_session_cookie_stops_working_after_signing_out() {
    let installation = Installation::with_owner().await;
    let owner = installation.visitor();
    let response = owner.sign_in(NAME, PASSWORD).await;
    let set_cookie = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.contains("SameSite=Lax"), "{set_cookie}");
    let (cookie, _) = set_cookie.split_once(';').unwrap();
    let copied = installation.visitor().get("/api/me").header(COOKIE, cookie);
    let copied_again = copied.try_clone().unwrap();
    assert_eq!(copied.send().await.unwrap().status(), 200);

    owner.delete("/api/session").send().await.unwrap();

    assert_eq!(copied_again.send().await.unwrap().status(), 401);
}

/// Reads the SQLite file whole, so that it finds a password wherever Corg
/// might have put it. The hashing is the same on Postgres.
#[tokio::test]
async fn passwords_are_stored_only_as_argon2_hashes() {
    let installation = Installation::with_owner().await;
    let Ok(database) = fs::read(installation.data.path().join("corg.db")) else {
        assert!(std::env::var("CORG_TEST_POSTGRES_URL").is_ok());
        return;
    };
    let contains = |text: &str| {
        database
            .windows(text.len())
            .any(|window| window == text.as_bytes())
    };

    assert!(contains("$argon2id$"));
    assert!(!contains(PASSWORD));
}
