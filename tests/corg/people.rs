use reqwest::header::COOKIE;
use serde_json::{Value, json};

use crate::support::{Installation, NAME, PASSWORD};

#[tokio::test]
async fn the_owner_can_add_a_member_who_can_then_sign_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let added = owner.add_member("Sam", "sams password").await;

    assert_eq!(added.status(), 201);
    let added: Value = added.json().await.unwrap();
    assert_eq!(
        (&added["name"], &added["role"]),
        (&json!("Sam"), &json!("member"))
    );
    let sam = installation.visitor();
    assert_eq!(sam.sign_in("Sam", "sams password").await.status(), 200);
    assert_eq!(
        sam.get_json("/api/me").await,
        json!({ "name": "Sam", "role": "member" })
    );
    assert_eq!(
        owner.get_json("/api/people").await,
        json!([
            { "id": 1, "name": NAME, "role": "owner" },
            { "id": added["id"], "name": "Sam", "role": "member" },
        ])
    );
}

#[tokio::test]
async fn a_member_needs_a_name_nobody_has_and_a_password_of_at_least_8_characters() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    assert_eq!(owner.add_member(" ", PASSWORD).await.status(), 422);
    assert_eq!(owner.add_member("Sam", "7 chars").await.status(), 422);
    assert_eq!(owner.add_member(NAME, PASSWORD).await.status(), 409);

    let people = owner.get_json("/api/people").await;
    assert_eq!(people.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn removing_a_member_stops_their_sessions_at_once() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let sam_elsewhere = installation.visitor();
    sam_elsewhere.sign_in("Sam", PASSWORD).await;
    let id = id_of(&owner.get_json("/api/people").await, "Sam");

    let removed = owner.delete(&format!("/api/people/{id}")).send().await;

    assert_eq!(removed.unwrap().status(), 204);
    for session in [&sam, &sam_elsewhere] {
        assert_eq!(session.get("/api/me").send().await.unwrap().status(), 401);
    }
    assert_eq!(sam.sign_in("Sam", PASSWORD).await.status(), 401);
    assert_eq!(
        owner.get_json("/api/people").await,
        json!([{ "id": 1, "name": NAME, "role": "owner" }])
    );
    let again = owner.delete(&format!("/api/people/{id}")).send().await;
    assert_eq!(again.unwrap().status(), 404);
}

#[tokio::test]
async fn the_owner_cannot_remove_themselves() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let id = id_of(&owner.get_json("/api/people").await, NAME);

    let refused = owner.delete(&format!("/api/people/{id}")).send().await;

    assert_eq!(refused.unwrap().status(), 409);
    assert_eq!(owner.get_json("/api/me").await["role"], "owner");
    assert_eq!(
        installation
            .visitor()
            .sign_in(NAME, PASSWORD)
            .await
            .status(),
        200
    );
}

#[tokio::test]
async fn members_are_refused_people_and_settings_in_the_api_and_the_web_ui() {
    let installation = Installation::with_owner().await;
    let sam = installation.member("Sam").await;
    let credentials = [("name", "Alex"), ("password", PASSWORD)];
    let household = [("household_name", "Sam's")];

    let attempts = [
        sam.get("/api/people"),
        sam.post("/api/people")
            .json(&json!({ "name": "Alex", "password": PASSWORD })),
        sam.delete("/api/people/1"),
        sam.get("/api/settings"),
        sam.put("/api/settings")
            .json(&json!({ "household_name": "Sam's" })),
        sam.get("/people"),
        sam.post("/people").form(&credentials),
        sam.post("/people/1/remove"),
        sam.get("/settings"),
        sam.post("/settings").form(&household),
    ];

    for attempt in attempts {
        let response = attempt.send().await.unwrap();
        assert_eq!(response.status(), 403, "{}", response.url());
    }
    let owner = installation.owner().await;
    assert_eq!(
        owner
            .get_json("/api/people")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(owner.get_json("/api/settings").await["household_name"], "");
}

#[tokio::test]
async fn people_and_settings_are_refused_to_anyone_not_signed_in() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();

    let attempts = [
        visitor.get("/api/people"),
        visitor
            .post("/api/people")
            .json(&json!({ "name": "Alex", "password": PASSWORD })),
        visitor.delete("/api/people/1"),
        visitor.get("/api/settings"),
        visitor
            .put("/api/settings")
            .json(&json!({ "household_name": "Mine" })),
    ];

    for attempt in attempts {
        let forged = attempt
            .try_clone()
            .unwrap()
            .header(COOKIE, "corg_session=made-up");
        assert_eq!(attempt.send().await.unwrap().status(), 401);
        assert_eq!(forged.send().await.unwrap().status(), 401);
    }
}

fn id_of(people: &Value, name: &str) -> i64 {
    let person = people
        .as_array()
        .unwrap()
        .iter()
        .find(|person| person["name"] == name);
    person.unwrap()["id"].as_i64().unwrap()
}
