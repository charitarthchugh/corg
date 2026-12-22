//! Connecting the browser extension to an installation, and saving the
//! Costco page a person is viewing with it.

use std::fs;

use reqwest::{
    Client, Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

fn sample(name: &str) -> Vec<u8> {
    fs::read(format!("tests/samples/costco/{name}")).unwrap()
}

/// Connects an extension for a person, the way the Browser extension page
/// does, and returns the connection with its code.
async fn connect(person: &Visitor, name: &str) -> Value {
    let response = person
        .post("/api/extension-connections")
        .json(&json!({ "name": name }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// The extension: it knows the installation's address and a connection
/// code, and has no cookies.
struct Extension {
    address: String,
    code: String,
    client: Client,
}

impl Extension {
    fn new(installation: &Installation, connection: &Value) -> Self {
        Self::with_code(installation, connection["code"].as_str().unwrap())
    }

    fn with_code(installation: &Installation, code: &str) -> Self {
        Self {
            address: installation.address().to_owned(),
            code: code.to_owned(),
            client: Client::new(),
        }
    }

    /// Asks who the connection is for.
    async fn check(&self) -> Response {
        self.get("/api/extension").await
    }

    async fn get(&self, path: &str) -> Response {
        self.client
            .get(format!("{}{path}", self.address))
            .bearer_auth(&self.code)
            .send()
            .await
            .unwrap()
    }

    /// Saves a captured page.
    async fn save(&self, membership: i64, page: Vec<u8>) -> Response {
        let file = Part::bytes(page).file_name("costco-page.html");
        let form = Form::new()
            .text("membership_id", membership.to_string())
            .part("file", file);
        self.client
            .post(format!("{}/api/imports", self.address))
            .bearer_auth(&self.code)
            .multipart(form)
            .send()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_connected_extension_saves_a_page_as_the_person_who_connected_it() {
    let installation = Installation::with_owner().await;
    let sam = installation.member("Sam").await;
    let membership = sam.add_membership("Gold Star").await;

    let connection = connect(&sam, "Sam's laptop").await;
    assert_eq!(connection["name"], "Sam's laptop");
    let extension = Extension::new(&installation, &connection);

    let checked = extension.check().await;
    assert_eq!(checked.status(), 200);
    let checked: Value = checked.json().await.unwrap();
    assert_eq!(checked["person"], "Sam");
    assert_eq!(
        checked["memberships"],
        json!([{ "id": membership, "name": "Gold Star" }])
    );

    let saved = extension
        .save(membership, sample("warehouse_receipt.html"))
        .await;
    assert_eq!(saved.status(), 201);
    let saved: Value = saved.json().await.unwrap();
    assert_eq!(saved["outcome"], "imported");
    assert_eq!(saved["purchase"]["added_by"], "Sam");

    let purchases = sam.get_json("/api/purchases").await;
    assert_eq!(purchases[0]["id"], saved["purchase"]["id"]);
}

#[tokio::test]
async fn a_revoked_connection_stops_working_at_once() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let kept = Extension::new(&installation, &connect(&owner, "Desktop").await);
    let lost = connect(&owner, "Lost laptop").await;
    let lost_extension = Extension::new(&installation, &lost);
    assert_eq!(lost_extension.check().await.status(), 200);

    let revoked = owner
        .delete(&format!("/api/extension-connections/{}", lost["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), 204);

    let refused = lost_extension.check().await;
    assert_eq!(refused.status(), 401);
    let refused: Value = refused.json().await.unwrap();
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("connection code does not work")
    );
    let refused = lost_extension
        .save(membership, sample("warehouse_receipt.html"))
        .await;
    assert_eq!(refused.status(), 401);
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));

    let connections = owner.get_json("/api/extension-connections").await;
    assert_eq!(connections.as_array().unwrap().len(), 1);
    assert_eq!(connections[0]["name"], "Desktop");
    assert_eq!(kept.check().await.status(), 200);
}

#[tokio::test]
async fn a_connection_code_is_shown_once_and_only_to_the_person_who_made_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let connection = connect(&sam, "Sam's laptop").await;
    let code = connection["code"].as_str().unwrap();
    assert!(code.len() >= 32);

    let listed = sam.get_json("/api/extension-connections").await;
    assert_eq!(
        listed,
        json!([{
            "id": connection["id"],
            "name": "Sam's laptop",
            "connected_at": connection["connected_at"],
        }])
    );
    assert_eq!(
        owner.get_json("/api/extension-connections").await,
        json!([])
    );

    // Not even the Owner can revoke another person's connection.
    let refused = owner
        .delete(&format!("/api/extension-connections/{}", connection["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 404);
    let extension = Extension::with_code(&installation, code);
    assert_eq!(extension.check().await.status(), 200);
}

#[tokio::test]
async fn a_connection_code_opens_nothing_but_saving_a_page() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let extension = Extension::new(&installation, &connect(&owner, "Desktop").await);

    for path in [
        "/api/purchases",
        "/api/me",
        "/api/people",
        "/api/extension-connections",
        "/api/kept",
    ] {
        assert_eq!(extension.get(path).await.status(), 401, "{path}");
    }
}

#[tokio::test]
async fn a_code_that_no_connection_has_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let extension = Extension::with_code(&installation, &"0".repeat(64));

    assert_eq!(extension.check().await.status(), 401);
    let refused = extension
        .save(membership, sample("warehouse_receipt.html"))
        .await;
    assert_eq!(refused.status(), 401);

    // Nor does a signed-in browser count as a connected extension.
    let unconnected = owner.get("/api/extension").send().await.unwrap();
    assert_eq!(unconnected.status(), 401);
}

#[tokio::test]
async fn a_connection_needs_a_name_and_a_person_who_is_signed_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let nameless = owner
        .post("/api/extension-connections")
        .json(&json!({ "name": "  " }))
        .send()
        .await
        .unwrap();
    assert_eq!(nameless.status(), 422);

    let stranger = installation
        .visitor()
        .post("/api/extension-connections")
        .json(&json!({ "name": "Stranger" }))
        .send()
        .await
        .unwrap();
    assert_eq!(stranger.status(), 401);
}

#[tokio::test]
async fn removing_a_person_ends_their_connections() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let extension = Extension::new(&installation, &connect(&sam, "Sam's laptop").await);
    let people = owner.get_json("/api/people").await;
    let sam_id = people[1]["id"].as_i64().unwrap();

    let removed = owner
        .delete(&format!("/api/people/{sam_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(removed.status(), 204);

    assert_eq!(extension.check().await.status(), 401);
}

#[tokio::test]
async fn the_extension_is_told_whether_a_save_needs_review_or_failed() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let extension = Extension::new(&installation, &connect(&owner, "Desktop").await);

    let saved = extension
        .save(membership, sample("warehouse_receipt_wrong_total.html"))
        .await;
    assert_eq!(saved.status(), 201);
    let saved: Value = saved.json().await.unwrap();
    assert_eq!(saved["purchase"]["needs_review"], true);

    let saved = extension
        .save(membership, sample("warehouse_return_receipt.html"))
        .await;
    assert_eq!(saved.status(), 201);
    let saved: Value = saved.json().await.unwrap();
    assert!(saved["return"]["id"].is_i64());

    let failed = extension
        .save(membership, sample("warehouse_purchase_list.html"))
        .await;
    assert_eq!(failed.status(), 422);
    let failed: Value = failed.json().await.unwrap();
    assert!(failed["error"].as_str().unwrap().contains("did not find"));
}
