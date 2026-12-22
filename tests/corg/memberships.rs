use serde_json::{Value, json};

use crate::support::{Installation, NAME};

#[tokio::test]
async fn a_household_can_record_several_memberships_and_rename_them() {
    let installation = Installation::with_owner().await;
    let owner = installation.signed_in_owner().await;
    assert_eq!(owner.get_json("/api/memberships").await, json!([]));

    let added = owner
        .post("/api/memberships")
        .json(&json!({ "name": " Robin's Executive " }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 201);
    let first: Value = added.json().await.unwrap();
    assert_eq!(first["name"], "Robin's Executive");
    let second = owner.add_membership("Sam's Gold Star").await;

    let renamed = owner
        .patch(&format!("/api/memberships/{second}"))
        .json(&json!({ "name": "Sam's Business" }))
        .send()
        .await
        .unwrap();
    assert_eq!(renamed.status(), 200);

    assert_eq!(
        owner.get_json("/api/memberships").await,
        json!([
            { "id": first["id"], "name": "Robin's Executive" },
            { "id": second, "name": "Sam's Business" },
        ])
    );
}

#[tokio::test]
async fn a_membership_is_not_a_sign_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.signed_in_owner().await;

    owner.add_membership("Sam's Gold Star").await;

    assert_eq!(owner.get_json("/api/me").await["name"], NAME);
    let response = installation
        .visitor()
        .sign_in("Sam's Gold Star", "any password")
        .await;
    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn a_membership_needs_a_name() {
    let installation = Installation::with_owner().await;
    let owner = installation.signed_in_owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let added = owner.post("/api/memberships").json(&json!({ "name": " " }));
    let renamed = owner
        .patch(&format!("/api/memberships/{membership}"))
        .json(&json!({ "name": "" }));

    assert_eq!(added.send().await.unwrap().status(), 422);
    assert_eq!(renamed.send().await.unwrap().status(), 422);
    assert_eq!(
        owner.get_json("/api/memberships").await,
        json!([{ "id": membership, "name": "Gold Star" }])
    );
}

#[tokio::test]
async fn renaming_a_membership_that_does_not_exist_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.signed_in_owner().await;

    let renamed = owner
        .patch("/api/memberships/41")
        .json(&json!({ "name": "Gold Star" }))
        .send()
        .await
        .unwrap();

    assert_eq!(renamed.status(), 404);
}

#[tokio::test]
async fn memberships_are_refused_to_people_who_are_not_signed_in() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();
    let name = json!({ "name": "Gold Star" });

    for request in [
        visitor.get("/api/memberships"),
        visitor.post("/api/memberships").json(&name),
        visitor.patch("/api/memberships/1").json(&name),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 401);
    }
}
