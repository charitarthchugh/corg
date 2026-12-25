//! Backups: the Owner creates one of all records and documents, and
//! restores it into a new, empty installation.

use std::{
    collections::BTreeSet,
    fs,
    io::{Cursor, Read, Write},
    time::Duration,
};

use reqwest::{
    Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::support::{Installation, NAME, PASSWORD, Visitor};

/// A file that Corg takes for a PDF.
const PDF: &[u8] = b"%PDF-1.4\nA receipt.";

/// Sends `body` to `path` and returns what Corg answered with `status`.
async fn post(person: &Visitor, path: &str, body: &Value, status: u16) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    response.json().await.unwrap()
}

/// Attaches `contents` to the purchase or return at `path` and returns the document.
async fn attached(person: &Visitor, path: &str, name: &str, contents: &[u8]) -> Value {
    let file = Part::bytes(contents.to_vec()).file_name(name.to_owned());
    let response = person
        .post(&format!("{path}/documents"))
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// Records a Warehouse Purchase of `quantity` bottles of olive oil and returns it.
async fn bought(person: &Visitor, membership: i64, purchased_on: &str, quantity: i64) -> Value {
    let purchase = json!({
        "purchased_on": purchased_on,
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [{
            "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": quantity, "price_cents": 1000,
        }],
        "tax_cents": 0,
        "total_cents": 1000,
    });
    post(person, "/api/purchases", &purchase, 201).await
}

/// Creates a backup as `person` and returns the file.
async fn backup_of(person: &Visitor) -> Vec<u8> {
    let response = person.get("/api/backup").send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.bytes().await.unwrap().to_vec()
}

/// Uploads `backup` to restore.
async fn restore(person: &Visitor, backup: Vec<u8>) -> Response {
    let file = Part::bytes(backup).file_name("corg-backup.zip");
    person
        .post("/api/backup/restore")
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap()
}

/// The contents of a document's file.
async fn file_of(person: &Visitor, document: &Value) -> Vec<u8> {
    let path = format!("/api/documents/{}/file", document["id"]);
    let response = person.get(&path).send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.bytes().await.unwrap().to_vec()
}

#[tokio::test]
async fn the_owner_can_back_up_an_installation_and_restore_it_into_a_new_one() {
    let old = Installation::with_owner().await;
    let owner = old.owner().await;
    let lees = json!({ "household_name": "The Lees" });
    owner.put("/api/settings").json(&lees).send().await.unwrap();
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-10", 2).await;
    let purchase_path = format!("/api/purchases/{}", purchase["id"]);
    let document = attached(&owner, &purchase_path, "receipt.pdf", PDF).await;

    let backup = backup_of(&owner).await;
    let new = Installation::new().await;
    let restored = restore(&new.visitor(), backup).await;

    assert_eq!(restored.status(), 201);
    // The people come with the backup, and sign in as they did before.
    let owner = new.owner().await;
    assert_eq!(owner.get_json("/api/settings").await, lees);
    assert_eq!(owner.get_json(&purchase_path).await, purchase);
    let documents = owner.get_json(&format!("{purchase_path}/documents")).await;
    assert_eq!(documents, json!([document]));
    assert_eq!(file_of(&owner, &document).await, PDF);
}

/// Uploads a sample document to import and returns what it was imported as.
async fn imported(person: &Visitor, membership: i64, sample: &str) -> Value {
    let document = fs::read(format!("tests/samples/costco/{sample}")).unwrap();
    let form = Form::new()
        .text("membership_id", membership.to_string())
        .part("file", Part::bytes(document).file_name(sample.to_owned()));
    let response = person
        .post("/api/imports")
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201, "{sample}");
    response.json().await.unwrap()
}

/// Records a return of bottles of olive oil, one line for each quantity,
/// and returns it.
async fn returned(
    person: &Visitor,
    membership: i64,
    returned_on: &str,
    quantities: &[i64],
) -> Value {
    let lines: Vec<Value> = quantities
        .iter()
        .map(|quantity| json!({ "item_number": "1234567", "quantity": quantity, "refund_cents": 500 * quantity }))
        .collect();
    let a_return = json!({
        "returned_on": returned_on,
        "membership_id": membership,
        "lines": lines,
        "refund_total_cents": 500 * quantities.iter().sum::<i64>(),
    });
    post(person, "/api/returns", &a_return, 201).await
}

/// Confirms that line `line` of `a_return` came from the only line of `purchase`.
async fn matched(person: &Visitor, a_return: &Value, line: usize, purchase: &Value) {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][line]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase["lines"][0]["id"] });
    let response = person.put(&path).json(&chosen).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

/// Fills a household with something of every kind of record: people, a
/// connected browser extension,
/// memberships, a Cardholder, categories, a Warehouse Purchase, an Online Order under
/// way, a discount, a Price Adjustment, returns with a confirmed match and
/// an Unmatched line, imported receipts of which one Needs Review,
/// documents, and a purchase in Trash that had a confirmed match.
async fn fill(installation: &Installation) -> Visitor {
    let owner = installation.owner().await;
    let lees = json!({ "household_name": "The Lees" });
    owner.put("/api/settings").json(&lees).send().await.unwrap();
    installation.member("Sam").await;
    let firefox = json!({ "name": "Firefox on the laptop" });
    post(&owner, "/api/extension-connections", &firefox, 201).await;
    let assistant = json!({ "name": "Assistant at home" });
    post(&owner, "/api/ai-client-connections", &assistant, 201).await;
    let gold = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    let sam = owner.get_json("/api/people").await[1]["id"].clone();
    let on_gold = format!("/api/memberships/{gold}/cardholders/{sam}");
    assert_eq!(owner.put(&on_gold).send().await.unwrap().status(), 200);
    let food = post(&owner, "/api/categories", &json!({ "name": "Food" }), 201).await;

    // Three bottles bought, one of them returned and matched; one more
    // returned and not matched yet.
    let oil = bought(&owner, gold, "2026-01-10", 3).await;
    let product = format!("/api/products/{}", oil["lines"][0]["product"]["id"]);
    let categorised = json!({ "name": "Olive Oil", "category_id": food["id"] });
    let changed = owner
        .patch(&product)
        .json(&categorised)
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 200);
    let oil_path = format!("/api/purchases/{}", oil["id"]);
    attached(&owner, &oil_path, "receipt.pdf", PDF).await;
    let adjustment = json!({ "adjusted_on": "2026-01-20", "amount_cents": 150 });
    let adjustments = format!(
        "{oil_path}/lines/{}/price-adjustments",
        oil["lines"][0]["id"]
    );
    post(&owner, &adjustments, &adjustment, 201).await;
    let back = returned(&owner, gold, "2026-02-01", &[1, 1]).await;
    matched(&owner, &back, 0, &oil).await;
    attached(
        &owner,
        &format!("/api/returns/{}", back["id"]),
        "return.pdf",
        b"%PDF-1.4\nA return.",
    )
    .await;

    // A purchase in Trash, with the confirmed match it had.
    let deleted = bought(&owner, executive, "2026-01-12", 2).await;
    let other_return = returned(&owner, executive, "2026-02-03", &[2]).await;
    matched(&owner, &other_return, 0, &deleted).await;
    let delete = format!("/api/purchases/{}?unmatch=true", deleted["id"]);
    assert_eq!(owner.delete(&delete).send().await.unwrap().status(), 200);

    // An Online Order with a discount, partly delivered.
    let order = json!({
        "order_number": "1122334455",
        "purchased_on": "2026-03-02",
        "membership_id": executive,
        "lines": [
            { "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999, "discount_cents": 5000 },
            { "item_number": "4000456", "name": "Bath Towels 6-pack", "quantity": 3, "price_cents": 5997 },
        ],
        "shipping_cents": 599,
        "fees_cents": 250,
        "tax_cents": 3690,
        "total_cents": 35535,
    });
    let order = post(&owner, "/api/online-orders", &order, 201).await;
    let progress = format!(
        "/api/purchases/{}/lines/{}/progress",
        order["id"], order["lines"][1]["id"]
    );
    let delivered = json!({ "ordered": 1, "delivered": 2 });
    let moved = owner.put(&progress).json(&delivered).send().await.unwrap();
    assert_eq!(moved.status(), 200);

    imported(&owner, gold, "warehouse_receipt.pdf").await;
    imported(&owner, gold, "warehouse_return_receipt.html").await;
    let wrong = imported(&owner, gold, "warehouse_receipt_wrong_total.html").await;
    assert_eq!(wrong["purchase"]["needs_review"], true);
    owner
}

/// Everything a person can see of a household: its records, and its
/// documents with the contents of their files.
async fn everything(owner: &Visitor) -> Value {
    let mut seen = serde_json::Map::new();
    let mut paths: Vec<String> = [
        "/api/settings",
        "/api/people",
        "/api/extension-connections",
        "/api/ai-client-connections",
        "/api/memberships",
        "/api/categories",
        "/api/purchases",
        "/api/returns",
        "/api/kept",
        "/api/return-lines/unmatched",
        "/api/needs-review",
        "/api/trash",
    ]
    .map(str::to_owned)
    .into();
    let mut products = BTreeSet::new();
    for (list, under) in [("/api/purchases", "purchases"), ("/api/returns", "returns")] {
        for summary in owner.get_json(list).await.as_array().unwrap() {
            let path = format!("/api/{under}/{}", summary["id"]);
            let opened = owner.get_json(&path).await;
            for line in opened["lines"].as_array().unwrap() {
                products.insert(line["product"]["id"].as_i64().unwrap());
            }
            let documents = format!("{path}/documents");
            for document in owner.get_json(&documents).await.as_array().unwrap() {
                let file = hex::encode(file_of(owner, document).await);
                seen.insert(
                    format!("the file of document {}", document["id"]),
                    json!(file),
                );
            }
            paths.extend([path, documents]);
        }
    }
    paths.extend(products.iter().map(|id| format!("/api/products/{id}")));
    for path in paths {
        seen.insert(path.clone(), owner.get_json(&path).await);
    }
    Value::Object(seen)
}

/// How many of the olive oil the household has Kept.
fn olive_oil_kept(everything: &Value) -> &Value {
    let kept = everything["/api/kept"].as_array().unwrap();
    let oil = kept
        .iter()
        .find(|kept| kept["product"]["item_number"] == "1234567");
    &oil.unwrap()["kept_quantity"]
}

/// Whether the installation is still waiting for its Owner.
async fn needs_setup(installation: &Installation) -> Value {
    installation.visitor().get_json("/api/setup").await["needed"].clone()
}

/// How many files the document folder holds.
fn stored_files(installation: &Installation) -> usize {
    match fs::read_dir(installation.data.path().join("documents")) {
        Ok(files) => files.count(),
        Err(_) => 0,
    }
}

/// The names of the files inside a backup, and the contents of each.
fn files_in(backup: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(backup)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut file = archive.by_index(index).unwrap();
            let mut contents = Vec::new();
            file.read_to_end(&mut contents).unwrap();
            let name = file.name().unwrap().into_owned();
            (name, contents)
        })
        .collect()
}

/// A backup made of these files.
fn backup_with(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in files {
        archive
            .start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        archive.write_all(contents).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

/// What `backup.json` in a backup says.
fn records_file(backup: &[u8]) -> Value {
    let files = files_in(backup);
    let (_, records) = files
        .iter()
        .find(|(name, _)| name == "backup.json")
        .unwrap();
    serde_json::from_slice(records).unwrap()
}

/// The message Corg refused a restore with.
async fn refusal(response: Response, status: u16) -> String {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    body["error"].as_str().unwrap().to_owned()
}

/// Checks that a restore that was refused left a new installation as new
/// and empty as it was.
async fn assert_unchanged(installation: &Installation) {
    assert_eq!(needs_setup(installation).await, true);
    assert_eq!(stored_files(installation), 0);
    let nobody = installation.visitor().sign_in(NAME, PASSWORD).await;
    assert_eq!(nobody.status(), 401);
}

/// Backs up a full household on `old`, restores it on `new` and checks
/// that everything is the same there.
async fn assert_moves(old: Installation, new: Installation) {
    assert_eq!(old.visitor().set_up(NAME, PASSWORD).await.status(), 201);
    let owner = fill(&old).await;
    let chrome = json!({ "name": "Chrome" });
    let extension = post(&owner, "/api/extension-connections", &chrome, 201).await;
    let assistant = json!({ "name": "Assistant" });
    let ai_client = post(&owner, "/api/ai-client-connections", &assistant, 201).await;
    let before = everything(&owner).await;
    // Of the 3 bottles bought, 1 went back with a confirmed match. The
    // Unmatched bottle and the purchase in Trash change nothing.
    assert_eq!(olive_oil_kept(&before), 2);
    assert_eq!(
        before["/api/trash"]["purchases"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        before["/api/return-lines/unmatched"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    let restored = restore(&new.visitor(), backup_of(&owner).await).await;

    assert_eq!(restored.status(), 201);
    let owner = new.owner().await;
    let after = everything(&owner).await;
    assert_eq!(after, before);
    assert_eq!(stored_files(&new), stored_files(&old));
    // A connected browser extension stays connected.
    let connected = reqwest::Client::new()
        .get(format!("{}/api/extension", new.address()))
        .bearer_auth(extension["code"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(connected.status(), 200);
    // So does an AI client, and its code is still not one of the extension.
    let ai_client = ai_client["code"].as_str().unwrap();
    let connected = reqwest::Client::new()
        .post(format!("{}/mcp", new.address()))
        .bearer_auth(ai_client)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .send()
        .await
        .unwrap();
    assert_eq!(connected.status(), 200);
    let as_extension = reqwest::Client::new()
        .get(format!("{}/api/extension", new.address()))
        .bearer_auth(ai_client)
        .send()
        .await
        .unwrap();
    assert_eq!(as_extension.status(), 401);
    // A Member signs in as before too.
    assert_eq!(new.visitor().sign_in("Sam", PASSWORD).await.status(), 200);

    // The household carries on where it was: new records get ids of their
    // own, and Trash gives back the match it remembered.
    let gold = before["/api/memberships"][0]["id"].as_i64().unwrap();
    let more = bought(&owner, gold, "2026-04-01", 1).await;
    let ids = |list: &Value| -> Vec<i64> {
        let list = list.as_array().unwrap();
        list.iter()
            .map(|record| record["id"].as_i64().unwrap())
            .collect()
    };
    assert!(!ids(&before["/api/purchases"]).contains(&more["id"].as_i64().unwrap()));
    attached(
        &owner,
        &format!("/api/purchases/{}", more["id"]),
        "receipt.pdf",
        PDF,
    )
    .await;
    returned(&owner, gold, "2026-04-02", &[1]).await;
    let in_trash = &before["/api/trash"]["purchases"][0]["id"];
    let back = post(
        &owner,
        &format!("/api/trash/purchases/{in_trash}/restore"),
        &json!({}),
        200,
    )
    .await;
    assert_eq!(back["matches_not_restored"], json!([]));
}

#[tokio::test]
async fn a_restored_backup_has_identical_records_matches_kept_quantities_and_documents() {
    assert_moves(Installation::new().await, Installation::new().await).await;
}

/// With `CORG_TEST_POSTGRES_URL` set, the other installation is on Postgres.
#[tokio::test]
async fn a_backup_made_on_sqlite_restores_on_the_other_database() {
    assert_moves(Installation::on_sqlite().await, Installation::new().await).await;
}

#[tokio::test]
async fn a_backup_made_on_the_other_database_restores_on_sqlite() {
    assert_moves(Installation::new().await, Installation::on_sqlite().await).await;
}

#[tokio::test]
async fn restoring_over_existing_data_is_refused() {
    let old = Installation::with_owner().await;
    let owner = old.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    bought(&owner, membership, "2026-01-10", 2).await;
    let backup = backup_of(&owner).await;
    // Another installation, already set up but with nothing recorded.
    let other = Installation::new().await;
    assert_eq!(other.visitor().set_up("Alex", PASSWORD).await.status(), 201);

    let message = "This installation is already set up. You can restore a backup only into a new, empty installation.";
    assert_eq!(
        refusal(restore(&other.visitor(), backup.clone()).await, 409).await,
        message
    );
    assert_eq!(refusal(restore(&owner, backup).await, 409).await, message);

    let alex = other.visitor();
    assert_eq!(alex.sign_in("Alex", PASSWORD).await.status(), 200);
    assert_eq!(alex.get_json("/api/purchases").await, json!([]));
    assert_eq!(alex.get_json("/api/memberships").await, json!([]));
    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_backup_says_its_format_version_and_an_unsupported_one_is_refused() {
    let old = Installation::with_owner().await;
    let backup = backup_of(&old.owner().await).await;
    assert_eq!(records_file(&backup)["format_version"], 1);
    let mut files = files_in(&backup);
    for (name, contents) in &mut files {
        if name == "backup.json" {
            let mut records: Value = serde_json::from_slice(contents).unwrap();
            records["format_version"] = json!(2);
            *contents = serde_json::to_vec(&records).unwrap();
        }
    }
    let new = Installation::new().await;

    let refused = restore(&new.visitor(), backup_with(&files)).await;

    assert_eq!(
        refusal(refused, 422).await,
        "That backup has format version 2. This Corg restores only format version 1, and restored nothing. Use the version of Corg that made the backup, or a newer version."
    );
    assert_unchanged(&new).await;
}

#[tokio::test]
async fn a_damaged_or_incomplete_backup_is_refused_and_changes_nothing() {
    let old = Installation::with_owner().await;
    let owner = old.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-10", 2).await;
    let purchase_path = format!("/api/purchases/{}", purchase["id"]);
    attached(
        &owner,
        &purchase_path,
        "first.pdf",
        b"%PDF-1.4\nThe first receipt.",
    )
    .await;
    attached(
        &owner,
        &purchase_path,
        "second.pdf",
        b"%PDF-1.4\nThe second receipt.",
    )
    .await;
    let backup = backup_of(&owner).await;

    let cut_short = backup[..backup.len() - 40].to_vec();
    let mut one_byte_wrong = backup.clone();
    let in_second_document = backup
        .windows(6)
        .position(|window| window == b"second")
        .unwrap();
    one_byte_wrong[in_second_document] = b'S';
    let files = files_in(&backup);
    let without_last_document = backup_with(&files[..files.len() - 1]);
    let without_records: Vec<_> = files
        .iter()
        .filter(|(name, _)| name != "backup.json")
        .cloned()
        .collect();
    let mut records = records_file(&backup);
    records["records"]["purchase"] = json!([]);
    let mut without_the_purchase = files.clone();
    without_the_purchase[0] = (
        "backup.json".to_owned(),
        serde_json::to_vec(&records).unwrap(),
    );
    records = records_file(&backup);
    records["records"]
        .as_object_mut()
        .unwrap()
        .remove("product");
    let mut without_products = files.clone();
    without_products[0] = (
        "backup.json".to_owned(),
        serde_json::to_vec(&records).unwrap(),
    );
    let new = Installation::new().await;

    for (damaged, what) in [
        (cut_short, "it is not a whole archive"),
        (
            b"Not a backup at all.".to_vec(),
            "it is not a whole archive",
        ),
        (one_byte_wrong, "the file of a document is damaged"),
        (without_last_document, "the file of a document is missing"),
        (backup_with(&without_records), "it has no records"),
        (
            backup_with(&without_the_purchase),
            "its records do not fit together",
        ),
        (
            backup_with(&without_products),
            "its records are not complete",
        ),
    ] {
        let refused = restore(&new.visitor(), damaged).await;

        assert_eq!(
            refusal(refused, 422).await,
            format!(
                "That file is not a Corg backup, or it is damaged or incomplete: {what}. Corg restored nothing."
            )
        );
        assert_unchanged(&new).await;
    }

    // The installation is still new, so the whole backup can be restored.
    assert_eq!(restore(&new.visitor(), backup).await.status(), 201);
    let owner = new.owner().await;
    assert_eq!(owner.get_json(&purchase_path).await, purchase);
    assert_eq!(stored_files(&new), 2);
}

#[tokio::test]
async fn only_the_owner_can_create_a_backup() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;

    for path in ["/api/backup", "/backup"] {
        let refused = member.get(path).send().await.unwrap();
        assert_eq!(refused.status(), 403, "{path}");
        assert!(
            refused
                .text()
                .await
                .unwrap()
                .contains("Only the Owner can do this.")
        );
    }
    let unsigned = installation
        .visitor()
        .get("/api/backup")
        .send()
        .await
        .unwrap();
    assert_eq!(unsigned.status(), 401);
    // A Member cannot restore one either: there are Members only where
    // there is data already.
    let backup = backup_of(&installation.owner().await).await;
    assert_eq!(restore(&member, backup).await.status(), 409);
}

#[tokio::test]
async fn the_photo_reading_models_are_not_in_a_backup_and_the_owner_is_told_to_download_them_again()
{
    let old = Installation::with_owner().await;
    let owner = old.owner().await;
    owner
        .post("/api/photo-models/download")
        .send()
        .await
        .unwrap();
    let installed = async {
        while owner.get_json("/api/photo-models").await["state"] != "installed" {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(Duration::from_secs(10), installed).await.unwrap();
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-10", 2).await;
    attached(
        &owner,
        &format!("/api/purchases/{}", purchase["id"]),
        "receipt.pdf",
        PDF,
    )
    .await;

    let backup = backup_of(&owner).await;

    // Only the records and the one document: 4,000 bytes of models would show.
    let names: Vec<String> = files_in(&backup)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(backup.len() < 4_000, "{} bytes", backup.len());
    let new = Installation::new().await;
    let restored = restore(&new.visitor(), backup).await;
    assert_eq!(restored.status(), 201);
    let restored: Value = restored.json().await.unwrap();
    assert_eq!(
        restored,
        json!({ "backup_created_at": "2026-01-01T12:00:00Z", "photo_models_installed": false })
    );
    let owner = new.owner().await;
    assert_eq!(
        owner.get_json("/api/photo-models").await["state"],
        "not_installed"
    );
}

#[tokio::test]
async fn the_pages_lead_the_owner_through_a_backup_and_a_restore() {
    let old = Installation::with_owner().await;
    let owner = fill(&old).await;
    let settings = owner
        .get("/settings")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        settings.contains("A backup contains private data"),
        "{settings}"
    );
    assert!(settings.contains("A backup does not contain the photo-reading models."));
    assert!(settings.contains(r#"<a class="btn" href="/backup" download>"#));
    let download = owner.get("/backup").send().await.unwrap();
    assert_eq!(download.status(), 200);
    assert_eq!(
        download.headers()["content-disposition"],
        r#"attachment; filename="corg-backup-2026-01-01.zip""#
    );
    let backup = download.bytes().await.unwrap().to_vec();

    let new = Installation::new().await;
    let visitor = new.visitor();
    let setup = visitor
        .get("/setup")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(setup.contains(r#"<a href="/setup/restore">restore a backup</a>"#));
    let page = visitor
        .get("/setup/restore")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(
            r#"<form class="group" method="post" action="/setup/restore" enctype="multipart/form-data">"#
        )
    );
    let upload = |backup: Vec<u8>| {
        let file = Part::bytes(backup).file_name("backup.zip");
        visitor
            .post("/setup/restore")
            .multipart(Form::new().part("file", file))
            .send()
    };

    let refused = upload(backup[..backup.len() / 2].to_vec()).await.unwrap();
    assert_eq!(refused.status(), 422);
    let refused = refused.text().await.unwrap();
    assert!(refused.contains("it is damaged or incomplete"), "{refused}");
    assert!(refused.contains(r#"action="/setup/restore""#));

    let restored = upload(backup.clone()).await.unwrap();
    assert_eq!(restored.status(), 201);
    let restored = restored.text().await.unwrap();
    assert!(
        restored.contains("Corg restored the backup of 2026-01-01"),
        "{restored}"
    );
    assert!(restored.contains("A backup does not contain the photo-reading models."));
    assert!(restored.contains(r#"<a class="btn suggested pill" href="/sign-in">Sign In</a>"#));

    let home = new
        .owner()
        .await
        .get("/")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(home.contains("The Lees"));
    // Once restored, the installation is no longer new.
    let again = upload(backup).await.unwrap();
    assert_eq!(again.status(), 409);
    let page = visitor.get("/setup/restore").send().await.unwrap();
    assert_eq!(page.url().path(), "/sign-in");
}

/// The tables that a backup leaves out on purpose: the list of migrations
/// that the database keeps for itself, and the sessions, so that everyone
/// signs in again after a restore.
const NOT_IN_A_BACKUP: [&str; 2] = ["seaql_migrations", "session"];

/// Fails when a table or a column is added and backups do not include it.
/// To fix it, add the table to the records of a backup, and to `fill`
/// above so that the backup of this test has a record of it.
#[tokio::test]
async fn every_kind_of_record_is_in_a_backup() {
    let installation = Installation::with_owner().await;
    let owner = fill(&installation).await;

    let backup = records_file(&backup_of(&owner).await);

    let records = backup["records"].as_object().unwrap();
    let mut tables = installation.tables().await;
    tables.retain(|table, _| !NOT_IN_A_BACKUP.contains(&table.as_str()));
    assert_eq!(
        records.keys().collect::<Vec<_>>(),
        tables.keys().collect::<Vec<_>>(),
        "the tables in a backup are not the tables of the database"
    );
    for (table, columns) in &tables {
        let first = records[table].as_array().unwrap().first();
        let first = first.unwrap_or_else(|| panic!("the backup has no {table} to check"));
        let fields: BTreeSet<String> = first.as_object().unwrap().keys().cloned().collect();
        assert_eq!(&fields, columns, "the fields of a {table} in a backup");
    }
}

/// A real backup of one purchase with one document, as its files.
async fn small_backup() -> Vec<(String, Vec<u8>)> {
    let old = Installation::with_owner().await;
    let owner = old.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-10", 2).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    attached(&owner, &path, "receipt.pdf", PDF).await;
    files_in(&backup_of(&owner).await)
}

#[tokio::test]
async fn a_backup_made_before_memberships_had_cardholders_is_restored() {
    let mut files = small_backup().await;
    let mut records: Value = serde_json::from_slice(&files[0].1).unwrap();
    let tables = records["records"].as_object_mut().unwrap();
    assert_eq!(tables.remove("cardholder"), Some(json!([])));
    files[0].1 = serde_json::to_vec(&records).unwrap();
    let new = Installation::new().await;

    let restored = restore(&new.visitor(), backup_with(&files)).await;

    assert_eq!(restored.status(), 201);
    assert_eq!(
        new.owner().await.get_json("/api/memberships").await,
        json!([{ "id": 1, "name": "Gold Star", "cardholders": [] }])
    );
}

#[tokio::test]
async fn a_backup_made_before_corg_remembered_the_document_read_from_is_restored() {
    let mut files = small_backup().await;
    let mut records: Value = serde_json::from_slice(&files[0].1).unwrap();
    let purchase = records["records"]["purchase"][0].as_object_mut().unwrap();
    assert_eq!(purchase.remove("read_from_document_id"), Some(Value::Null));
    files[0].1 = serde_json::to_vec(&records).unwrap();
    let new = Installation::new().await;

    let restored = restore(&new.visitor(), backup_with(&files)).await;

    assert_eq!(restored.status(), 201);
    let purchases = new.owner().await.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
}

/// The files of a backup with its one document replaced by `contents`,
/// and its record saying the size that `contents` has.
fn with_document_of(mut files: Vec<(String, Vec<u8>)>, contents: Vec<u8>) -> Vec<u8> {
    let mut records: Value = serde_json::from_slice(&files[0].1).unwrap();
    records["records"]["document"][0]["size_bytes"] = json!(contents.len());
    files[0].1 = serde_json::to_vec(&records).unwrap();
    assert!(files[1].0.starts_with("documents/"));
    files[1].1 = contents;
    backup_with(&files)
}

#[tokio::test]
async fn a_backup_larger_than_the_installation_restores_is_refused_and_changes_nothing() {
    let files = small_backup().await;
    let new = Installation::restoring_at_most(64 * 1024).await;
    let too_large = "That backup, or its content, is larger than 64 KB, the maximum that this installation restores. Corg restored nothing. To restore a larger backup, start Corg with a higher CORG_MAX_RESTORE_MB.";

    // An upload of more than that is not taken in at all.
    let noise: Vec<u8> = (0..100 * 1024).map(|_| rand::random()).collect();
    let refused = restore(&new.visitor(), noise).await;
    assert_eq!(refusal(refused, 413).await, too_large);
    assert_unchanged(&new).await;

    // Nor is a small archive that unpacks into documents of more.
    let unpacks_large = with_document_of(files.clone(), vec![b' '; 100 * 1024]);
    assert!(unpacks_large.len() < 64 * 1024);
    let refused = restore(&new.visitor(), unpacks_large).await;
    assert_eq!(refusal(refused, 413).await, too_large);
    assert_unchanged(&new).await;

    // Nor one whose records unpack into more.
    let mut padded = files.clone();
    padded[0].1.extend(vec![b' '; 100 * 1024]);
    let refused = restore(&new.visitor(), backup_with(&padded)).await;
    assert_eq!(
        refusal(refused, 422).await,
        "That file is not a Corg backup, or it is damaged or incomplete: its records are larger than the records of a backup can be. Corg restored nothing."
    );
    assert_unchanged(&new).await;

    // The backup as it was made fits, and is restored.
    let restored = restore(&new.visitor(), backup_with(&files)).await;
    assert_eq!(restored.status(), 201);
    assert_eq!(stored_files(&new), 1);
}

#[tokio::test]
async fn a_backup_with_a_document_larger_than_a_document_can_be_is_refused() {
    let files = small_backup().await;
    let new = Installation::new().await;

    // A document is at most 20 MB. This one unpacks into 21 MB.
    let oversized = with_document_of(files, vec![b' '; 21 * 1024 * 1024]);
    let refused = restore(&new.visitor(), oversized).await;

    assert_eq!(
        refusal(refused, 422).await,
        "That file is not a Corg backup, or it is damaged or incomplete: a document is larger than a document can be. Corg restored nothing."
    );
    assert_unchanged(&new).await;
}

#[tokio::test]
async fn a_backup_holds_the_documents_and_not_the_holding_folder_or_the_copies_of_the_database() {
    // An installation that an older Corg left: starting on it copies the database.
    let installation = Installation::start_in(crate::support::data_of_an_older_corg())
        .await
        .unwrap();
    let owner = installation.owner().await;
    let purchases = owner.get_json("/api/purchases").await;
    let path = format!("/api/purchases/{}", purchases[0]["id"]);
    // The file of its one document did not come with it.
    let lost = owner.get_json(&format!("{path}/documents")).await;
    let remove = |document: &Value| owner.delete(&format!("/api/documents/{}", document["id"]));
    assert_eq!(remove(&lost[0]).send().await.unwrap().status(), 204);
    attached(&owner, &path, "kept.pdf", b"%PDF-1.4\nKept.").await;
    let removed = attached(&owner, &path, "removed.pdf", b"%PDF-1.4\nRemoved.").await;
    assert_eq!(remove(&removed).send().await.unwrap().status(), 204);
    let in_folder = |folder: &str| {
        fs::read_dir(installation.data.path().join(folder))
            .unwrap()
            .count()
    };
    assert_eq!(in_folder("documents"), 1);
    assert_eq!(in_folder("removed-documents"), 1);
    assert_eq!(in_folder("database-copies"), 1);

    let backup = backup_of(&owner).await;

    let files = files_in(&backup);
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    let stored = fs::read_dir(installation.data.path().join("documents")).unwrap();
    let stored: Vec<_> = stored.map(|file| file.unwrap().file_name()).collect();
    let document = format!("documents/{}", stored[0].to_str().unwrap());
    assert_eq!(names, ["backup.json", document.as_str()]);
    assert_eq!(files[1].1, b"%PDF-1.4\nKept.");
}
