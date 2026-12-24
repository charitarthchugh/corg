//! Trash: deleting purchases and returns, restoring them, and their
//! permanent removal after 30 days.

use std::fs;

use chrono::TimeDelta;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use crate::support::{Installation, NAME, Visitor, return_receipt_with_wrong_total};

/// A file that Corg takes for a PDF.
const PDF: &[u8] = b"%PDF-1.4\nA receipt.";

/// Attaches [`PDF`] to the purchase or return at `path` and returns the document.
async fn attached(person: &Visitor, path: &str) -> Value {
    let file = Part::bytes(PDF.to_vec()).file_name("receipt.pdf");
    let response = person
        .post(&format!("{path}/documents"))
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// Sends `body` to `path` and returns what Corg answered with `status`.
async fn post(person: &Visitor, path: &str, body: &Value, status: u16) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    response.json().await.unwrap()
}

/// Deletes what is at `path` and returns what Corg answered with `status`.
async fn delete(person: &Visitor, path: &str, status: u16) -> Value {
    let response = person.delete(path).send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    response.json().await.unwrap()
}

async fn status_of(person: &Visitor, path: &str) -> u16 {
    person.get(path).send().await.unwrap().status().as_u16()
}

/// Records a Warehouse Purchase of `quantity` of one product and returns it.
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

/// Records a return of `quantity` of that product and returns it.
async fn returned(person: &Visitor, membership: i64, returned_on: &str, quantity: i64) -> Value {
    let a_return = json!({
        "returned_on": returned_on,
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "quantity": quantity, "refund_cents": 500 * quantity }],
        "refund_total_cents": 500 * quantity,
    });
    post(person, "/api/returns", &a_return, 201).await
}

/// Confirms that the only line of `a_return` came from the only line of `purchase`.
async fn matched(person: &Visitor, a_return: &Value, purchase: &Value, status: u16) -> Value {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][0]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase["lines"][0]["id"] });
    let response = person.put(&path).json(&chosen).send().await.unwrap();
    assert_eq!(response.status(), status);
    response.json().await.unwrap()
}

/// How many files the document folder holds.
fn stored_files(installation: &Installation) -> usize {
    match fs::read_dir(installation.data.path().join("documents")) {
        Ok(files) => files.count(),
        Err(_) => 0,
    }
}

/// The contents of each file in the holding folder.
fn held_files(installation: &Installation) -> Vec<Vec<u8>> {
    match fs::read_dir(installation.data.path().join("removed-documents")) {
        Ok(files) => files
            .map(|file| fs::read(file.unwrap().path()).unwrap())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Uploads the sample receipt to import and returns the status and the answer.
async fn import_receipt(person: &Visitor, membership: i64) -> (u16, Value) {
    let receipt = fs::read("tests/samples/costco/warehouse_receipt.pdf").unwrap();
    let form = Form::new()
        .text("membership_id", membership.to_string())
        .part("file", Part::bytes(receipt).file_name("receipt.pdf"));
    let response = person
        .post("/api/imports")
        .multipart(form)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.json().await.unwrap())
}

/// Uploads a receipt of a return to import and returns the status and the
/// answer.
async fn import_return_receipt(
    person: &Visitor,
    membership: i64,
    receipt: Vec<u8>,
) -> (u16, Value) {
    let form = Form::new()
        .text("membership_id", membership.to_string())
        .part("file", Part::bytes(receipt).file_name("return.html"));
    let response = person
        .post("/api/imports")
        .multipart(form)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.json().await.unwrap())
}

/// The sample receipt of a return.
fn return_receipt() -> Vec<u8> {
    fs::read("tests/samples/costco/warehouse_return_receipt.html").unwrap()
}

/// How many of the product are Kept.
async fn kept(person: &Visitor) -> i64 {
    let kept = person.get_json("/api/kept").await;
    kept.as_array()
        .unwrap()
        .iter()
        .map(|product| product["kept_quantity"].as_i64().unwrap())
        .sum()
}

#[tokio::test]
async fn a_deleted_purchase_moves_to_trash_and_no_longer_counts() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let stays = bought(&owner, membership, "2026-01-10", 1).await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    assert_eq!(kept(&owner).await, 3);

    // A Member can delete, as they can add and change.
    let member = installation.member("Sam").await;
    let deleted = delete(&member, &path, 200).await;

    // The clock of the tests stands at noon on 1 January 2026.
    let in_trash = json!({
        "id": purchase["id"],
        "kind": "warehouse",
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership": { "id": membership, "name": "Gold Star" },
        "total_cents": 1000,
        "needs_review": false,
        "deleted_at": "2026-01-01T12:00:00Z",
        "permanently_removed_at": "2026-01-31T12:00:00Z",
    });
    assert_eq!(deleted, in_trash);
    assert_eq!(
        owner.get_json("/api/trash").await,
        json!({ "purchases": [in_trash], "returns": [] })
    );
    assert_eq!(status_of(&owner, &path).await, 404);
    let purchases = owner.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(purchases[0]["id"], stays["id"]);
    assert_eq!(kept(&owner).await, 1);
    let product = format!("/api/products/{}", purchase["lines"][0]["product"]["id"]);
    let history = owner.get_json(&product).await;
    assert_eq!(history["purchase_lines"].as_array().unwrap().len(), 1);
    // What is in Trash cannot be deleted again, or changed.
    delete(&owner, &path, 404).await;
    let unsigned = installation.visitor();
    assert_eq!(unsigned.delete(&path).send().await.unwrap().status(), 401);
    assert_eq!(status_of(&unsigned, "/api/trash").await, 401);
}

#[tokio::test]
async fn deleting_a_return_puts_its_goods_back_in_kept() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 3).await;
    let a_return = returned(&owner, membership, "2026-02-01", 2).await;
    let unmatched = returned(&owner, membership, "2026-02-03", 1).await;
    matched(&owner, &a_return, &purchase, 200).await;
    assert_eq!(kept(&owner).await, 1);
    let path = format!("/api/returns/{}", a_return["id"]);

    let deleted = delete(&owner, &path, 200).await;

    let in_trash = json!({
        "id": a_return["id"],
        "returned_on": "2026-02-01",
        "membership": { "id": membership, "name": "Gold Star" },
        "refund_total_cents": 1000,
        "needs_review": false,
        "review_note": null,
        "deleted_at": "2026-01-01T12:00:00Z",
        "permanently_removed_at": "2026-01-31T12:00:00Z",
    });
    assert_eq!(deleted, in_trash);
    assert_eq!(kept(&owner).await, 3);
    assert_eq!(
        owner.get_json("/api/trash").await,
        json!({ "purchases": [], "returns": [in_trash] })
    );
    assert_eq!(status_of(&owner, &path).await, 404);
    let returns = owner.get_json("/api/returns").await;
    assert_eq!(returns.as_array().unwrap().len(), 1);
    assert_eq!(returns[0]["id"], unmatched["id"]);
    delete(&owner, &path, 404).await;

    // A return line in Trash is not waiting to be matched either.
    let other = format!("/api/returns/{}", unmatched["id"]);
    delete(&owner, &other, 200).await;
    assert_eq!(
        owner.get_json("/api/return-lines/unmatched").await,
        json!([])
    );
}

#[tokio::test]
async fn deleting_a_purchase_with_confirmed_matches_warns_then_makes_them_unmatched() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let a_return = returned(&owner, membership, "2026-02-01", 1).await;
    matched(&owner, &a_return, &purchase, 200).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    let return_path = format!("/api/returns/{}", a_return["id"]);

    let warning = delete(&owner, &path, 409).await;

    assert_eq!(
        warning,
        json!({
            "error": "1 return line has a confirmed match to this purchase. If you delete the purchase, it becomes Unmatched.",
            "confirmed_return_lines": 1,
            "delete_anyway": "?unmatch=true",
        })
    );
    // Nothing has changed yet.
    assert_eq!(status_of(&owner, &path).await, 200);
    assert_eq!(kept(&owner).await, 1);
    let still_matched = owner.get_json(&return_path).await;
    assert_eq!(
        still_matched["lines"][0]["purchase_line"]["id"],
        purchase["lines"][0]["id"]
    );

    delete(&owner, &format!("{path}?unmatch=true"), 200).await;

    assert_eq!(kept(&owner).await, 0);
    let unmatched = owner.get_json(&return_path).await;
    assert_eq!(unmatched["lines"][0]["purchase_line"], Value::Null);
    let waiting = owner.get_json("/api/return-lines/unmatched").await;
    assert_eq!(waiting.as_array().unwrap().len(), 1);
    assert_eq!(waiting[0]["id"], a_return["lines"][0]["id"]);
    // Nothing can be returned to a purchase in Trash.
    matched(&owner, &a_return, &purchase, 404).await;
}

#[tokio::test]
async fn restoring_a_purchase_brings_back_its_documents_and_matches() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    let document = attached(&owner, &path).await;
    let file = format!("/api/documents/{}/file", document["id"]);
    let a_return = returned(&owner, membership, "2026-02-01", 1).await;
    let was_matched = matched(&owner, &a_return, &purchase, 200).await;
    delete(&owner, &format!("{path}?unmatch=true"), 200).await;
    // In Trash, its documents are out of sight with it.
    assert_eq!(status_of(&owner, &format!("{path}/documents")).await, 404);
    assert_eq!(status_of(&owner, &file).await, 404);
    let restore = format!("/api/trash/purchases/{}/restore", purchase["id"]);
    let unsigned = installation.visitor();
    assert_eq!(unsigned.post(&restore).send().await.unwrap().status(), 401);

    let member = installation.member("Sam").await;
    let restored = post(&member, &restore, &json!({}), 200).await;

    assert_eq!(
        restored,
        json!({ "purchase": purchase, "matches_not_restored": [] })
    );
    assert_eq!(owner.get_json(&path).await, purchase);
    assert_eq!(
        owner.get_json(&format!("{path}/documents")).await,
        json!([document])
    );
    let contents = owner.get(&file).send().await.unwrap();
    assert_eq!(contents.status(), 200);
    assert_eq!(contents.bytes().await.unwrap(), PDF);
    // The match is as the Owner confirmed it, and counts again.
    let return_path = format!("/api/returns/{}", a_return["id"]);
    let now_matched = owner.get_json(&return_path).await;
    assert_eq!(now_matched, was_matched);
    assert_eq!(
        now_matched["lines"][0]["purchase_line"]["confirmed_by"],
        NAME
    );
    assert_eq!(kept(&owner).await, 1);
    assert_eq!(
        owner.get_json("/api/trash").await,
        json!({ "purchases": [], "returns": [] })
    );
    // It is no longer in Trash to restore.
    post(&owner, &restore, &json!({}), 404).await;
}

#[tokio::test]
async fn restoring_a_return_brings_back_its_documents_and_the_matches_that_are_still_valid() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let first = returned(&owner, membership, "2026-02-01", 2).await;
    let first_path = format!("/api/returns/{}", first["id"]);
    let document = attached(&owner, &first_path).await;
    let first_matched = matched(&owner, &first, &purchase, 200).await;
    delete(&owner, &first_path, 200).await;
    assert_eq!(
        status_of(&owner, &format!("{first_path}/documents")).await,
        404
    );
    let restore_first = format!("/api/trash/returns/{}/restore", first["id"]);

    // Nothing else was returned meanwhile, so the match is still valid.
    let restored = post(&owner, &restore_first, &json!({}), 200).await;
    assert_eq!(
        restored,
        json!({ "return": first_matched, "matches_not_restored": [] })
    );
    assert_eq!(kept(&owner).await, 0);
    assert_eq!(
        owner.get_json(&format!("{first_path}/documents")).await,
        json!([document])
    );

    // While the return is in Trash again, one of the two goes back on
    // another return.
    delete(&owner, &first_path, 200).await;
    let second = returned(&owner, membership, "2026-02-03", 1).await;
    matched(&owner, &second, &purchase, 200).await;
    assert_eq!(kept(&owner).await, 1);

    let restored = post(&owner, &restore_first, &json!({}), 200).await;

    assert_eq!(restored["return"]["lines"][0]["purchase_line"], Value::Null);
    assert_eq!(
        restored["matches_not_restored"],
        json!([{
            "return_id": first["id"],
            "return_line_id": first["lines"][0]["id"],
            "product": first["lines"][0]["product"],
            "quantity": 2,
            "reason": "The return line is for 2, but only 1 can still be returned on the purchase line of its match.",
        }])
    );
    assert_eq!(kept(&owner).await, 1);
    let waiting = owner.get_json("/api/return-lines/unmatched").await;
    assert_eq!(waiting.as_array().unwrap().len(), 1);
    assert_eq!(waiting[0]["id"], first["lines"][0]["id"]);
    // The match that was not restored does not come back later by itself.
    let second_path = format!("/api/returns/{}", second["id"]);
    delete(&owner, &second_path, 200).await;
    assert_eq!(kept(&owner).await, 2);
}

#[tokio::test]
async fn a_match_between_a_purchase_and_a_return_in_trash_comes_back_when_both_are_restored() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let a_return = returned(&owner, membership, "2026-02-01", 1).await;
    let was_matched = matched(&owner, &a_return, &purchase, 200).await;
    let purchase_path = format!("/api/purchases/{}", purchase["id"]);
    let return_path = format!("/api/returns/{}", a_return["id"]);
    delete(&owner, &format!("{purchase_path}?unmatch=true"), 200).await;
    delete(&owner, &return_path, 200).await;

    let restore = format!("/api/trash/returns/{}/restore", a_return["id"]);
    let restored = post(&owner, &restore, &json!({}), 200).await;

    assert_eq!(restored["return"]["lines"][0]["purchase_line"], Value::Null);
    assert_eq!(
        restored["matches_not_restored"][0]["reason"],
        "Its purchase is in Trash. If you restore that purchase, Corg restores the match."
    );

    let restore = format!("/api/trash/purchases/{}/restore", purchase["id"]);
    let restored = post(&owner, &restore, &json!({}), 200).await;

    assert_eq!(restored["matches_not_restored"], json!([]));
    assert_eq!(owner.get_json(&return_path).await, was_matched);
    assert_eq!(kept(&owner).await, 1);
}

#[tokio::test]
async fn after_30_days_in_trash_a_record_is_permanently_removed_with_its_documents() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let purchase_path = format!("/api/purchases/{}", purchase["id"]);
    let document = attached(&owner, &purchase_path).await;
    let a_return = returned(&owner, membership, "2026-02-01", 1).await;
    let return_path = format!("/api/returns/{}", a_return["id"]);
    attached(&owner, &return_path).await;
    let stays = bought(&owner, membership, "2026-01-20", 1).await;
    attached(&owner, &format!("/api/purchases/{}", stays["id"])).await;
    delete(&owner, &purchase_path, 200).await;
    installation.pass(TimeDelta::days(1));
    delete(&owner, &return_path, 200).await;

    // One second before the purchase has been in Trash for 30 days.
    installation.pass(TimeDelta::days(29) - TimeDelta::seconds(1));
    let trash = owner.get_json("/api/trash").await;
    assert_eq!(trash["purchases"][0]["id"], purchase["id"]);
    assert_eq!(trash["returns"][0]["id"], a_return["id"]);
    assert_eq!(stored_files(&installation), 3);

    installation.pass(TimeDelta::seconds(1));
    // The Owner signed in 30 days ago, and must sign in again.
    let owner = installation.owner().await;
    let trash = owner.get_json("/api/trash").await;
    assert_eq!(trash["purchases"], json!([]));
    assert_eq!(trash["returns"][0]["id"], a_return["id"]);
    assert_eq!(stored_files(&installation), 2);
    let restore = format!("/api/trash/purchases/{}/restore", purchase["id"]);
    post(&owner, &restore, &json!({}), 404).await;
    let file = format!("/api/documents/{}/file", document["id"]);
    assert_eq!(status_of(&owner, &file).await, 404);

    installation.pass(TimeDelta::days(1));
    assert_eq!(
        owner.get_json("/api/trash").await,
        json!({ "purchases": [], "returns": [] })
    );
    assert_eq!(stored_files(&installation), 1);
    let restore = format!("/api/trash/returns/{}/restore", a_return["id"]);
    post(&owner, &restore, &json!({}), 404).await;
    // What was never deleted is untouched.
    let purchases = owner.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(kept(&owner).await, 1);
}

#[tokio::test]
async fn the_files_of_what_is_permanently_removed_move_to_the_holding_folder() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (_, imported) = import_receipt(&owner, membership).await;
    let purchase_path = format!("/api/purchases/{}", imported["purchase"]["id"]);
    attached(&owner, &purchase_path).await;
    bought(&owner, membership, "2026-01-15", 2).await;
    let a_return = returned(&owner, membership, "2026-02-01", 1).await;
    let return_path = format!("/api/returns/{}", a_return["id"]);
    attached(&owner, &return_path).await;
    delete(&owner, &purchase_path, 200).await;
    delete(&owner, &return_path, 200).await;
    assert_eq!(stored_files(&installation), 3);
    assert_eq!(held_files(&installation), Vec::<Vec<u8>>::new());

    installation.pass(TimeDelta::days(30));
    let owner = installation.owner().await;

    assert_eq!(
        owner.get_json("/api/trash").await,
        json!({ "purchases": [], "returns": [] })
    );
    assert_eq!(stored_files(&installation), 0);
    let mut held = held_files(&installation);
    held.sort_by_key(Vec::len);
    let receipt = fs::read("tests/samples/costco/warehouse_receipt.pdf").unwrap();
    assert!(held == [PDF.to_vec(), PDF.to_vec(), receipt]);
}

#[tokio::test]
async fn what_expired_while_corg_was_not_running_is_removed_when_it_starts() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    attached(&owner, &path).await;
    delete(&owner, &path, 200).await;
    assert_eq!(stored_files(&installation), 1);

    installation.pass(TimeDelta::days(31));
    let installation = installation.restart().await;

    // Nobody has asked Corg for anything yet.
    assert_eq!(stored_files(&installation), 0);
    let owner = installation.owner().await;
    let restore = format!("/api/trash/purchases/{}/restore", purchase["id"]);
    post(&owner, &restore, &json!({}), 404).await;
}

#[tokio::test]
async fn a_restored_return_is_told_when_its_purchase_was_permanently_removed() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(&owner, membership, "2026-01-15", 2).await;
    let a_return = returned(&owner, membership, "2026-02-01", 1).await;
    matched(&owner, &a_return, &purchase, 200).await;
    let purchase_path = format!("/api/purchases/{}", purchase["id"]);
    delete(&owner, &format!("{purchase_path}?unmatch=true"), 200).await;
    installation.pass(TimeDelta::days(10));
    delete(&owner, &format!("/api/returns/{}", a_return["id"]), 200).await;
    installation.pass(TimeDelta::days(25));
    let owner = installation.owner().await;

    let restore = format!("/api/trash/returns/{}/restore", a_return["id"]);
    let restored = post(&owner, &restore, &json!({}), 200).await;

    assert_eq!(restored["return"]["lines"][0]["purchase_line"], Value::Null);
    assert_eq!(
        restored["matches_not_restored"][0]["reason"],
        "The purchase line of its match does not exist now."
    );
}

#[tokio::test]
async fn importing_a_receipt_whose_purchase_is_in_trash_offers_to_restore_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (status, imported) = import_receipt(&owner, membership).await;
    assert_eq!(status, 201);
    let purchase = imported["purchase"].clone();
    let path = format!("/api/purchases/{}", purchase["id"]);
    delete(&owner, &path, 200).await;

    let (status, again) = import_receipt(&owner, membership).await;

    let restore = format!("/api/trash/purchases/{}/restore", purchase["id"]);
    assert_eq!(status, 200);
    assert_eq!(
        again,
        json!({
            "outcome": "in_trash",
            "purchase": purchase,
            "changed": [],
            "left_alone": [],
            "restore": restore,
        })
    );
    // Nothing was restored or recorded without the person saying so.
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
    assert_eq!(stored_files(&installation), 1);

    post(&owner, &restore, &json!({}), 200).await;
    let (status, again) = import_receipt(&owner, membership).await;
    assert_eq!(status, 200);
    assert_eq!(
        again,
        json!({
            "outcome": "already_imported",
            "purchase": purchase,
            "changed": [],
            "left_alone": [],
        })
    );

    // Once it is permanently removed, the receipt is new to Corg again.
    delete(&owner, &path, 200).await;
    installation.pass(TimeDelta::days(30));
    let owner = installation.owner().await;
    let (status, afresh) = import_receipt(&owner, membership).await;
    assert_eq!(status, 201);
    assert_eq!(afresh["outcome"], "imported");
    assert_ne!(afresh["purchase"]["id"], purchase["id"]);
    assert_eq!(stored_files(&installation), 1);
}

#[tokio::test]
async fn recording_an_online_order_that_is_in_trash_offers_to_restore_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = json!({
        "order_number": "1122334455",
        "purchased_on": "2026-03-02",
        "membership_id": membership,
        "lines": [
            { "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999 },
        ],
        "shipping_cents": 0,
        "fees_cents": 0,
        "tax_cents": 0,
        "total_cents": 29999,
    });
    let recorded = post(&owner, "/api/online-orders", &order, 201).await;
    delete(&owner, &format!("/api/purchases/{}", recorded["id"]), 200).await;

    let refused = post(&owner, "/api/online-orders", &order, 409).await;

    assert_eq!(
        refused,
        json!({
            "error": "Online Order 1122334455 is in Trash. Restore it, and do not record it again.",
            "restore": format!("/api/trash/purchases/{}/restore", recorded["id"]),
        })
    );
    // After 30 days the order number is free again.
    installation.pass(TimeDelta::days(30));
    let owner = installation.owner().await;
    post(&owner, "/api/online-orders", &order, 201).await;
}

#[tokio::test]
async fn importing_an_online_order_that_is_in_trash_offers_to_restore_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let import = || async {
        let order = fs::read("tests/samples/costco/online_order_in_progress.pdf").unwrap();
        let form = Form::new()
            .text("membership_id", membership.to_string())
            .part("file", Part::bytes(order).file_name("order.pdf"));
        let response = owner.post("/api/imports").multipart(form);
        let response = response.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap())
    };
    let (status, imported) = import().await;
    assert_eq!(status, 201);
    let purchase = imported["purchase"].clone();
    delete(&owner, &format!("/api/purchases/{}", purchase["id"]), 200).await;

    let (status, again) = import().await;

    assert_eq!(status, 200);
    assert_eq!(again["outcome"], "in_trash");
    assert_eq!(again["purchase"], purchase);
    assert_eq!(
        again["restore"],
        format!("/api/trash/purchases/{}/restore", purchase["id"])
    );
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
    assert_eq!(stored_files(&installation), 1);
}

#[tokio::test]
async fn a_return_in_trash_is_left_out_of_needs_review_and_cannot_be_approved_there() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (status, imported) =
        import_return_receipt(&owner, membership, return_receipt_with_wrong_total()).await;
    assert_eq!(status, 201);
    let a_return = imported["return"].clone();
    assert_eq!(a_return["needs_review"], true);
    let review = owner.get_json("/api/needs-review").await;
    assert_eq!(review["returns"][0]["id"], a_return["id"]);
    let path = format!("/api/returns/{}", a_return["id"]);

    delete(&owner, &path, 200).await;

    let nothing_to_review = json!({ "purchases": [], "returns": [] });
    assert_eq!(owner.get_json("/api/needs-review").await, nothing_to_review);
    assert_eq!(owner.get_json("/api/returns").await, json!([]));
    assert_eq!(
        owner.get_json("/api/return-lines/unmatched").await,
        json!([])
    );
    assert_eq!(status_of(&owner, &path).await, 404);
    assert_eq!(status_of(&owner, &format!("{path}/documents")).await, 404);
    let trash = owner.get_json("/api/trash").await;
    assert_eq!(trash["purchases"], json!([]));
    assert_eq!(trash["returns"].as_array().unwrap().len(), 1);
    assert_eq!(trash["returns"][0]["id"], a_return["id"]);
    // It cannot be approved while it is in Trash.
    let approve = format!("{path}/approve");
    post(&owner, &approve, &json!({}), 404).await;

    // Restored, it still Needs Review, and can be approved.
    let restore = format!("/api/trash/returns/{}/restore", a_return["id"]);
    let restored = post(&owner, &restore, &json!({}), 200).await;
    assert_eq!(restored["return"], a_return);
    assert_eq!(restored["matches_not_restored"], json!([]));
    let review = owner.get_json("/api/needs-review").await;
    assert_eq!(review["returns"].as_array().unwrap().len(), 1);
    assert_eq!(review["returns"][0]["id"], a_return["id"]);
    let approved = post(&owner, &approve, &json!({}), 200).await;
    assert_eq!(approved["needs_review"], false);
    assert_eq!(owner.get_json("/api/needs-review").await, nothing_to_review);
}

#[tokio::test]
async fn importing_a_return_receipt_whose_return_is_in_trash_offers_to_restore_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (status, imported) = import_return_receipt(&owner, membership, return_receipt()).await;
    assert_eq!(status, 201);
    let a_return = imported["return"].clone();
    let path = format!("/api/returns/{}", a_return["id"]);
    delete(&owner, &path, 200).await;

    let (status, again) = import_return_receipt(&owner, membership, return_receipt()).await;

    let restore = format!("/api/trash/returns/{}/restore", a_return["id"]);
    assert_eq!(status, 200);
    assert_eq!(
        again,
        json!({
            "outcome": "in_trash",
            "return": a_return,
            "changed": [],
            "left_alone": [],
            "restore": restore,
        })
    );
    // Nothing was restored or recorded without the person saying so.
    assert_eq!(owner.get_json("/api/returns").await, json!([]));
    assert_eq!(
        owner.get_json("/api/return-lines/unmatched").await,
        json!([])
    );
    assert_eq!(stored_files(&installation), 1);

    post(&owner, &restore, &json!({}), 200).await;
    let (status, again) = import_return_receipt(&owner, membership, return_receipt()).await;
    assert_eq!(status, 200);
    assert_eq!(
        again,
        json!({
            "outcome": "already_imported",
            "return": a_return,
            "changed": [],
            "left_alone": [],
        })
    );

    // Once it is permanently removed, the receipt is new to Corg again.
    delete(&owner, &path, 200).await;
    installation.pass(TimeDelta::days(30));
    let owner = installation.owner().await;
    let (status, afresh) = import_return_receipt(&owner, membership, return_receipt()).await;
    assert_eq!(status, 201);
    assert_eq!(afresh["outcome"], "imported");
    assert_ne!(afresh["return"]["id"], a_return["id"]);
    assert_eq!(stored_files(&installation), 1);
}
