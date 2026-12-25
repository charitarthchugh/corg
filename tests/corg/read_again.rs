//! Reading an imported purchase or return again from its document.

use std::fs;

use reqwest::Response;
use serde_json::{Value, json};

use crate::{
    photo_imports::{assert_has_the_printed_lines, on_the_photo, photo},
    support::{
        Installation, Page, Visitor, data_of_an_older_corg, sample, text_line, upload,
        warehouse_purchase,
    },
};

/// Imports a document that Corg has not seen and returns what it was
/// imported as: the purchase or the return.
async fn import(person: &Visitor, membership: i64, name: &str, contents: Vec<u8>) -> Value {
    let response = upload(person, membership, name, contents).await;
    assert_eq!(response.status(), 201, "{name}");
    let mut imported: Value = response.json().await.unwrap();
    assert_eq!(imported["outcome"], "imported", "{name}");
    match imported.get("purchase") {
        Some(_) => imported["purchase"].take(),
        None => imported["return"].take(),
    }
}

/// Asks Corg to read a purchase or return again, without accepting what
/// will go.
async fn ask(person: &Visitor, path: &str) -> Response {
    let path = format!("{path}/read-again");
    person.post(&path).send().await.unwrap()
}

/// Has Corg read a purchase or return again, accepting what will go.
async fn accept(person: &Visitor, path: &str) -> Response {
    let path = format!("{path}/read-again?accept=true");
    person.post(&path).send().await.unwrap()
}

async fn body(response: Response, status: u16) -> Value {
    assert_eq!(response.status(), status);
    response.json().await.unwrap()
}

/// A purchase or return without the ids of its lines, which a new reading
/// replaces.
fn without_line_ids(mut record: Value) -> Value {
    for line in record["lines"].as_array_mut().unwrap() {
        line.as_object_mut().unwrap().remove("id");
    }
    record
}

/// The sample warehouse receipt as a person might wrongly correct it:
/// another date, warehouse, tax and total, and one line of another product.
fn wrong_correction(membership: i64) -> Value {
    json!({
        "purchased_on": "2020-02-02",
        "warehouse": "Elsewhere",
        "membership_id": membership,
        "lines": [
            { "item_number": "7654321", "name": "Something Else", "quantity": 3, "price_cents": 300, "discount_cents": 100 },
        ],
        "tax_cents": 1,
        "total_cents": 201,
    })
}

#[tokio::test]
async fn a_member_reads_a_corrected_purchase_again_after_accepting_what_will_go() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;
    let name = "warehouse_receipt.html";
    let first = import(&member, membership, name, sample(name)).await;
    let path = format!("/api/purchases/{}", first["id"]);
    let corrected = member.put(&path).json(&wrong_correction(membership));
    let corrected = body(corrected.send().await.unwrap(), 200).await;
    let documents = member.get_json(&format!("{path}/documents")).await;
    let file = format!("/api/documents/{}/file", first["read_from_document_id"]);
    let kept = member.get(&file).send().await.unwrap().bytes().await;

    let warning = body(ask(&member, &path).await, 409).await;

    assert_eq!(
        warning,
        json!({
            "error": "If Corg reads this purchase again from its document, the new reading replaces it. Corrections that people made to it are lost. Confirmed matches that become Unmatched: 0. Matches of returns in Trash that do not come back when you restore the return: 0. Price Adjustments that are removed: 0. You cannot undo this.",
            "confirmed_matches": 0,
            "matches_of_returns_in_trash": 0,
            "price_adjustments": 0,
            "read_again_anyway": "?accept=true",
        })
    );
    // Nothing has changed yet.
    assert_eq!(member.get_json(&path).await, corrected);

    let again = body(accept(&member, &path).await, 200).await;

    assert_eq!(again["id"], first["id"]);
    assert_eq!(without_line_ids(again.clone()), without_line_ids(first));
    assert_eq!(member.get_json(&path).await, again);
    // The document is as it was.
    assert_eq!(
        member.get_json(&format!("{path}/documents")).await,
        documents
    );
    let now = member.get(&file).send().await.unwrap().bytes().await;
    assert_eq!(now.unwrap(), kept.unwrap());
}
/// Confirms the match of a line of a return to a line of a purchase.
async fn confirm_match(person: &Visitor, a_return: &Value, line: usize, purchase_line: &Value) {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][line]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase_line["id"] });
    let matched = person.put(&path).json(&chosen).send().await.unwrap();
    assert_eq!(matched.status(), 200);
}

/// Imports the sample receipt and the sample return receipt, and confirms
/// the match of both return lines to the purchase: the almond milk and the
/// bath tissue. Returns the purchase, and the return as it was before.
async fn bought_and_returned(person: &Visitor, membership: i64) -> (Value, Value) {
    let name = "warehouse_receipt.html";
    let purchase = import(person, membership, name, sample(name)).await;
    let name = "warehouse_return_receipt.html";
    let a_return = import(person, membership, name, sample(name)).await;
    let a_return = person
        .get_json(&format!("/api/returns/{}", a_return["id"]))
        .await;
    confirm_match(person, &a_return, 0, &purchase["lines"][2]).await;
    confirm_match(person, &a_return, 1, &purchase["lines"][4]).await;
    (purchase, a_return)
}

#[tokio::test]
async fn reading_a_purchase_again_makes_its_matches_unmatched_and_removes_its_price_adjustments() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (purchase, a_return) = bought_and_returned(&owner, membership).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    let return_path = format!("/api/returns/{}", a_return["id"]);
    for amount in [100, 50] {
        let adjustments = format!(
            "{path}/lines/{}/price-adjustments",
            purchase["lines"][0]["id"]
        );
        let adjustment = json!({ "adjusted_on": "2026-11-20", "amount_cents": amount });
        let recorded = owner.post(&adjustments).json(&adjustment).send().await;
        assert_eq!(recorded.unwrap().status(), 201);
    }
    let before = owner.get_json(&path).await;
    let matched = owner.get_json(&return_path).await;

    let warning = body(ask(&owner, &path).await, 409).await;

    assert_eq!(
        warning["error"],
        "If Corg reads this purchase again from its document, the new reading replaces it. Corrections that people made to it are lost. Confirmed matches that become Unmatched: 2. Matches of returns in Trash that do not come back when you restore the return: 0. Price Adjustments that are removed: 2. You cannot undo this."
    );
    assert_eq!(warning["confirmed_matches"], 2);
    assert_eq!(warning["price_adjustments"], 2);
    // Nothing has changed yet.
    assert_eq!(owner.get_json(&path).await, before);
    assert_eq!(owner.get_json(&return_path).await, matched);

    let again = body(accept(&owner, &path).await, 200).await;

    for line in again["lines"].as_array().unwrap() {
        assert_eq!(line["price_adjustments"], json!([]));
        assert_eq!(line["price_adjustments_cents"], 0);
    }
    let unmatched = owner.get_json(&return_path).await;
    for line in unmatched["lines"].as_array().unwrap() {
        assert_eq!(line["purchase_line"], Value::Null);
    }
    let waiting = owner.get_json("/api/return-lines/unmatched").await;
    assert_eq!(waiting.as_array().unwrap().len(), 2);
    // Its goods are Kept again, and the lines can be matched to the new
    // purchase lines.
    assert_eq!(
        owner.get_json(&return_path).await,
        a_return_suggesting(&a_return, &again)
    );
    confirm_match(&owner, &unmatched, 0, &again["lines"][2]).await;
}

#[tokio::test]
async fn the_warning_counts_the_matches_that_restoring_a_return_from_trash_would_bring_back() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (purchase, a_return) = bought_and_returned(&owner, membership).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    // In Trash, the return remembers both of its matches to the purchase.
    let return_path = format!("/api/returns/{}", a_return["id"]);
    let deleted = owner.delete(&return_path).send().await.unwrap();
    assert_eq!(deleted.status(), 200);

    let warning = body(ask(&owner, &path).await, 409).await;

    assert_eq!(
        warning,
        json!({
            "error": "If Corg reads this purchase again from its document, the new reading replaces it. Corrections that people made to it are lost. Confirmed matches that become Unmatched: 0. Matches of returns in Trash that do not come back when you restore the return: 2. Price Adjustments that are removed: 0. You cannot undo this.",
            "confirmed_matches": 0,
            "matches_of_returns_in_trash": 2,
            "price_adjustments": 0,
            "read_again_anyway": "?accept=true",
        })
    );
    let page = format!("/purchases/{}", purchase["id"]);
    let read_again = format!("{page}/read-again");
    let page = Page::open(&owner, &page).await;
    let page = page.submit(&owner, &read_again, &[]).await;
    assert_eq!(page.status, 409);
    assert_eq!(
        page.texts("main li"),
        [
            "The corrections that people made to the purchase",
            "Confirmed matches, which become Unmatched: 0",
            "Matches of returns in Trash, which do not come back when you restore the return: 2",
            "Price Adjustments: 0",
        ]
    );

    body(accept(&owner, &path).await, 200).await;

    // What the person was told has happened: the return comes back
    // without its matches.
    let restore = format!("/api/trash/returns/{}/restore", a_return["id"]);
    let restored = body(owner.post(&restore).send().await.unwrap(), 200).await;
    let not_restored = restored["matches_not_restored"].as_array().unwrap();
    assert_eq!(not_restored.len(), 2);
    for line in restored["return"]["lines"].as_array().unwrap() {
        assert_eq!(line["purchase_line"], Value::Null);
    }
}

#[tokio::test]
async fn the_warning_counts_the_matches_that_restoring_a_purchase_from_trash_would_bring_back() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let (purchase, a_return) = bought_and_returned(&owner, membership).await;
    let path = format!("/api/returns/{}", a_return["id"]);
    // In Trash, the purchase remembers both matches of the return to it.
    let purchase_path = format!("/api/purchases/{}?unmatch=true", purchase["id"]);
    let deleted = owner.delete(&purchase_path).send().await.unwrap();
    assert_eq!(deleted.status(), 200);

    let warning = body(ask(&owner, &path).await, 409).await;

    assert_eq!(
        warning,
        json!({
            "error": "If Corg reads this return again from its document, the new reading replaces it. Corrections that people made to it are lost. Confirmed matches that become Unmatched: 0. Matches of purchases in Trash that do not come back when you restore the purchase: 2. You cannot undo this.",
            "confirmed_matches": 0,
            "matches_of_purchases_in_trash": 2,
            "read_again_anyway": "?accept=true",
        })
    );
    let page = format!("/returns/{}", a_return["id"]);
    let read_again = format!("{page}/read-again");
    let page = Page::open(&owner, &page).await;
    let page = page.submit(&owner, &read_again, &[]).await;
    assert_eq!(page.status, 409);
    assert_eq!(
        page.texts("main li"),
        [
            "The corrections that people made to the return",
            "Confirmed matches, which become Unmatched: 0",
            "Matches of purchases in Trash, which do not come back when you restore the purchase: 2",
        ]
    );

    body(accept(&owner, &path).await, 200).await;

    // What the person was told has happened: the purchase comes back
    // without the matches.
    let restore = format!("/api/trash/purchases/{}/restore", purchase["id"]);
    let restored = body(owner.post(&restore).send().await.unwrap(), 200).await;
    assert_eq!(restored["purchase"]["id"], purchase["id"]);
    let again = owner.get_json(&path).await;
    for line in again["lines"].as_array().unwrap() {
        assert_eq!(line["purchase_line"], Value::Null);
    }
}

/// A return as it is when every line has a Suggested Match on a purchase
/// whose lines were replaced: the same, but for the ids of those lines.
fn a_return_suggesting(a_return: &Value, purchase: &Value) -> Value {
    let mut a_return = a_return.clone();
    let lines = a_return["lines"].as_array_mut().unwrap();
    for (line, purchase_line) in lines.iter_mut().zip([2, 4]) {
        assert!(line["suggested_match"].is_object());
        line["suggested_match"]["id"] = purchase["lines"][purchase_line]["id"].clone();
    }
    a_return
}

#[tokio::test]
async fn reading_a_return_again_replaces_it_and_makes_its_own_return_lines_unmatched() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;
    let (_, first) = bought_and_returned(&member, membership).await;
    let path = format!("/api/returns/{}", first["id"]);
    // A wrong correction that keeps the lines, and so their matches.
    let lines: Vec<Value> = first["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            json!({
                "id": line["id"],
                "item_number": line["product"]["item_number"],
                "quantity": line["quantity"],
                "refund_cents": 1,
            })
        })
        .collect();
    let correction = json!({
        "returned_on": "2020-02-02",
        "membership_id": membership,
        "lines": lines,
        "refund_total_cents": 2,
    });
    let corrected = member.put(&path).json(&correction).send().await.unwrap();
    let corrected = body(corrected, 200).await;
    assert!(corrected["lines"][0]["purchase_line"].is_object());
    let documents = member.get_json(&format!("{path}/documents")).await;

    let warning = body(ask(&member, &path).await, 409).await;

    assert_eq!(
        warning,
        json!({
            "error": "If Corg reads this return again from its document, the new reading replaces it. Corrections that people made to it are lost. Confirmed matches that become Unmatched: 2. Matches of purchases in Trash that do not come back when you restore the purchase: 0. You cannot undo this.",
            "confirmed_matches": 2,
            "matches_of_purchases_in_trash": 0,
            "read_again_anyway": "?accept=true",
        })
    );
    assert_eq!(member.get_json(&path).await, corrected);

    let again = body(accept(&member, &path).await, 200).await;

    // The date, the lines and the refund total are those of the document
    // again, and no line is matched.
    assert_eq!(again["id"], first["id"]);
    assert_eq!(without_line_ids(again.clone()), without_line_ids(first));
    assert_eq!(member.get_json(&path).await, again);
    assert_eq!(
        member.get_json(&format!("{path}/documents")).await,
        documents
    );
    let waiting = member.get_json("/api/return-lines/unmatched").await;
    assert_eq!(waiting.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn reading_again_leaves_product_names_categories_and_the_service_mark_as_they_are() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "warehouse_receipt.html";
    let first = import(&owner, membership, name, sample(name)).await;
    let category = owner
        .post("/api/categories")
        .json(&json!({ "name": "Food" }));
    let category = body(category.send().await.unwrap(), 201).await;
    let changes = [
        json!({ "name": "Organic Eggs", "category_id": category["id"] }),
        json!({ "is_service": true }),
    ];
    for (line, changes) in changes.iter().enumerate() {
        let product = format!("/api/products/{}", first["lines"][line]["product"]["id"]);
        let changed = owner.patch(&product).json(changes).send().await.unwrap();
        assert_eq!(changed.status(), 200);
    }
    let path = format!("/api/purchases/{}", first["id"]);
    let before = owner.get_json(&path).await;
    assert_eq!(before["lines"][0]["product"]["name"], "Organic Eggs");
    assert_eq!(before["lines"][0]["product"]["category"]["name"], "Food");
    assert_eq!(before["lines"][1]["product"]["is_service"], true);

    let again = body(accept(&owner, &path).await, 200).await;

    assert_eq!(without_line_ids(again), without_line_ids(before));
}

/// The progress of each line of a purchase, in order.
fn progress_of(purchase: &Value) -> Vec<Value> {
    let lines = purchase["lines"].as_array().unwrap();
    lines.iter().map(|line| line["progress"].clone()).collect()
}

#[tokio::test]
async fn reading_an_online_order_again_gives_its_details_and_the_progress_of_each_line() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_in_progress.html";
    let first = import(&owner, membership, name, sample(name)).await;
    let path = format!("/api/purchases/{}", first["id"]);
    // A person corrects the order wrongly: its date and amounts, one line
    // in place of four, and that line Delivered.
    let correction = json!({
        "order_number": first["order_number"],
        "purchased_on": "2020-02-02",
        "membership_id": membership,
        "lines": [{
            "id": first["lines"][1]["id"],
            "item_number": first["lines"][1]["product"]["item_number"],
            "quantity": 5,
            "price_cents": 500,
        }],
        "order_discount_cents": 1,
        "shipping_cents": 2,
        "fees_cents": 3,
        "tax_cents": 4,
        "total_cents": 508,
    });
    let order = format!("/api/online-orders/{}", first["id"]);
    let corrected = owner.put(&order).json(&correction).send().await.unwrap();
    assert_eq!(corrected.status(), 200);
    let progress = format!("{path}/lines/{}/progress", first["lines"][1]["id"]);
    let delivered = json!({ "ordered": 0, "shipped": 0, "delivered": 5, "cancelled": 0 });
    let moved = owner.put(&progress).json(&delivered).send().await.unwrap();
    assert_eq!(moved.status(), 200);

    let again = body(accept(&owner, &path).await, 200).await;

    assert_eq!(again["kind"], "online");
    assert_eq!(again["order_number"], "1000000003");
    assert_eq!(again["purchased_on"], "2026-11-09");
    assert_eq!(again["order_discount_cents"], 1000);
    assert_eq!(again["shipping_cents"], 499);
    assert_eq!(again["fees_cents"], 0);
    assert_eq!(again["tax_cents"], 767);
    assert_eq!(again["total_cents"], 10562);
    // Delivered, Shipped, Ordered and Cancelled, as the document says.
    assert_eq!(progress_of(&again), progress_of(&first));
    assert_eq!(again["lines"][1]["progress"]["shipped"], 2);
    assert_eq!(without_line_ids(again), without_line_ids(first));
}

#[tokio::test]
async fn a_purchase_that_does_not_add_up_needs_review_again_after_it_is_read_again() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "warehouse_receipt_wrong_total.html";
    let first = import(&owner, membership, name, sample(name)).await;
    assert_eq!(first["needs_review"], true);
    let path = format!("/api/purchases/{}", first["id"]);
    let approved = owner.post(&format!("{path}/approve")).send().await.unwrap();
    assert_eq!(body(approved, 200).await["needs_review"], false);

    let again = body(accept(&owner, &path).await, 200).await;

    assert_eq!(again["needs_review"], true);
    assert_eq!(again["review_note"], first["review_note"]);
    let waiting = owner.get_json("/api/needs-review").await;
    assert_eq!(waiting["purchases"][0]["id"], first["id"]);
}

#[tokio::test]
async fn a_return_that_adds_up_does_not_need_review_after_it_is_read_again() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "warehouse_return_receipt.pdf";
    let first = import(&owner, membership, name, sample(name)).await;
    assert_eq!(first["needs_review"], false);
    let path = format!("/api/returns/{}", first["id"]);

    let again = body(accept(&owner, &path).await, 200).await;

    assert_eq!(again["needs_review"], false);
    assert_eq!(again["review_note"], Value::Null);
    assert_eq!(again["refund_total_cents"], 3320);
}

#[tokio::test]
async fn a_photo_is_read_again_with_what_the_reader_finds_now_and_needs_review_again() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // An older reader took the price of the eggs for 19.88.
    let misread = on_the_photo().into_iter().map(|line| match &*line.text {
        "19.38" => text_line("19.88", [907.0, 1293.0, 1050.0, 1358.0]),
        _ => line,
    });
    installation.photo_reader.finds(misread.collect());
    let first = import(&owner, membership, "receipt.jpg", photo()).await;
    assert_eq!(first["lines"][5]["price_cents"], 1988);
    let path = format!("/api/purchases/{}", first["id"]);
    let approved = owner.post(&format!("{path}/approve")).send().await.unwrap();
    assert_eq!(body(approved, 200).await["needs_review"], false);

    installation.photo_reader.finds(on_the_photo());
    let again = body(accept(&owner, &path).await, 200).await;

    assert_has_the_printed_lines(&again);
    assert_eq!(again["total_cents"], 7241);
    assert_eq!(again["needs_review"], true);
    let note = again["review_note"].as_str().unwrap();
    assert!(note.starts_with("Corg read it from a photo."), "{note}");
    // The reader was given the photo that Corg kept.
    assert_eq!(installation.photo_reader.photos().last(), Some(&photo()));
}

async fn refusal(response: Response, status: u16) -> String {
    let body = body(response, status).await;
    body["error"].as_str().unwrap().to_owned()
}

const NO_DOCUMENT: &str = "Corg has no document that it read this purchase from, so it cannot read it again. A purchase that was entered by hand, or imported by an older Corg, has none.";

#[tokio::test]
async fn a_purchase_or_return_entered_by_hand_cannot_be_read_again() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = warehouse_purchase(membership, "2026-01-15", &[("1234567", "Olive Oil", 2)]);
    let purchase = owner.post("/api/purchases").json(&purchase).send().await;
    let purchase = body(purchase.unwrap(), 201).await;
    assert_eq!(purchase["read_from_document_id"], Value::Null);
    let a_return = json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "quantity": 1, "refund_cents": 500 }],
        "refund_total_cents": 500,
    });
    let a_return = owner.post("/api/returns").json(&a_return).send().await;
    let a_return = body(a_return.unwrap(), 201).await;
    // A document attached later is not one it was read from.
    let attach = format!("/api/purchases/{}/documents", purchase["id"]);
    let file = reqwest::multipart::Part::bytes(sample("warehouse_receipt.pdf")).file_name("r.pdf");
    let form = reqwest::multipart::Form::new().part("file", file);
    let attached = owner.post(&attach).multipart(form).send().await.unwrap();
    assert_eq!(attached.status(), 201);
    let path = format!("/api/purchases/{}", purchase["id"]);
    let return_path = format!("/api/returns/{}", a_return["id"]);

    assert_eq!(refusal(ask(&owner, &path).await, 409).await, NO_DOCUMENT);
    assert_eq!(refusal(accept(&owner, &path).await, 409).await, NO_DOCUMENT);
    assert_eq!(
        refusal(accept(&owner, &return_path).await, 409).await,
        NO_DOCUMENT.replace("purchase", "return")
    );
    assert_eq!(owner.get_json(&path).await, purchase);
}

#[tokio::test]
async fn what_is_in_trash_cannot_be_read_again() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "warehouse_receipt.html";
    let purchase = import(&owner, membership, name, sample(name)).await;
    let name = "warehouse_return_receipt.html";
    let a_return = import(&owner, membership, name, sample(name)).await;

    for path in [
        format!("/api/purchases/{}", purchase["id"]),
        format!("/api/returns/{}", a_return["id"]),
    ] {
        assert_eq!(owner.delete(&path).send().await.unwrap().status(), 200);

        assert_eq!(ask(&owner, &path).await.status(), 404);
        assert_eq!(accept(&owner, &path).await.status(), 404);
    }
}

#[tokio::test]
async fn a_purchase_imported_by_an_older_corg_cannot_be_read_again() {
    let installation = Installation::start_in(data_of_an_older_corg())
        .await
        .unwrap();
    let owner = installation.owner().await;
    let purchases = owner.get_json("/api/purchases").await;
    let path = format!("/api/purchases/{}", purchases[0]["id"]);
    let before = owner.get_json(&path).await;
    assert!(before["receipt_number"].is_string());

    assert_eq!(refusal(accept(&owner, &path).await, 409).await, NO_DOCUMENT);

    assert_eq!(owner.get_json(&path).await, before);
}

/// Puts other contents in the place of the only file in the document
/// folder, or takes the file away: what a damaged disk does.
fn damage_the_document(installation: &Installation, contents: Option<Vec<u8>>) {
    let folder = installation.data.path().join("documents");
    let files: Vec<_> = fs::read_dir(folder).unwrap().collect();
    assert_eq!(files.len(), 1);
    let file = files[0].as_ref().unwrap().path();
    match contents {
        Some(contents) => fs::write(file, contents).unwrap(),
        None => fs::remove_file(file).unwrap(),
    }
}

/// A sample page with every occurrence of some text replaced.
fn sample_with(name: &str, from: &str, to: &str) -> Vec<u8> {
    let page = String::from_utf8(sample(name)).unwrap();
    assert!(page.contains(from), "{name} does not have {from}");
    page.replace(from, to).into_bytes()
}

#[tokio::test]
async fn a_document_that_no_longer_reads_as_the_same_purchase_changes_nothing() {
    let receipt = "warehouse_receipt.html";
    let order = "online_order_in_progress.html";
    let cases = [
        (
            receipt,
            None,
            "The file of the document that Corg read this purchase from is not in the document folder. Corg changed nothing.",
        ),
        (
            receipt,
            Some(b"Not a receipt".to_vec()),
            "Corg could not read the document of this purchase again. This file is not a PDF, a saved Costco page, or a JPEG or PNG photo of a receipt. Corg changed nothing.",
        ),
        (
            receipt,
            Some(sample_with(
                receipt,
                "21099920100422611071815",
                "21099920100422611071816",
            )),
            "Corg read the document again and found receipt number 21099920100422611071816, but receipt number 21099920100422611071815 is recorded. Corg changed nothing.",
        ),
        (
            receipt,
            Some(sample("warehouse_return_receipt.html")),
            "Corg read the document again and found a return, but this is a Warehouse Purchase. Corg changed nothing.",
        ),
        (
            receipt,
            Some(sample(order)),
            "Corg read the document again and found an Online Order, but this is a Warehouse Purchase. Corg changed nothing.",
        ),
        (
            order,
            Some(sample_with(order, "1000000003", "1000000004")),
            "Corg read the document again and found order number 1000000004, but order number 1000000003 is recorded. Corg changed nothing.",
        ),
        (
            order,
            Some(sample(receipt)),
            "Corg read the document again and found a Warehouse Purchase, but this is an Online Order. Corg changed nothing.",
        ),
    ];
    for (name, damaged, said) in cases {
        let installation = Installation::with_owner().await;
        let owner = installation.owner().await;
        let membership = owner.add_membership("Gold Star").await;
        let first = import(&owner, membership, name, sample(name)).await;
        let path = format!("/api/purchases/{}", first["id"]);
        let before = owner.get_json(&path).await;
        damage_the_document(&installation, damaged);

        // It says so before it warns, and also to a person who accepted.
        assert_eq!(refusal(ask(&owner, &path).await, 422).await, said);
        assert_eq!(refusal(accept(&owner, &path).await, 422).await, said);

        assert_eq!(owner.get_json(&path).await, before, "{said}");
    }
}

#[tokio::test]
async fn a_document_that_no_longer_reads_as_the_same_return_changes_nothing() {
    let receipt = "warehouse_return_receipt.html";
    let cases = [
        (
            sample("warehouse_receipt.html"),
            "Corg read the document again and found a Warehouse Purchase, but this is a return. Corg changed nothing.",
        ),
        (
            sample_with(
                receipt,
                "21099920500072611141102",
                "21099920500072611141103",
            ),
            "Corg read the document again and found receipt number 21099920500072611141103, but receipt number 21099920500072611141102 is recorded. Corg changed nothing.",
        ),
        (
            b"%PDF-1.7 not a PDF".to_vec(),
            "Corg could not read the document of this return again. Corg could not read this PDF. It is possibly damaged, protected, or a scan without text. Corg changed nothing.",
        ),
    ];
    for (damaged, said) in cases {
        let installation = Installation::with_owner().await;
        let owner = installation.owner().await;
        let membership = owner.add_membership("Gold Star").await;
        let first = import(&owner, membership, receipt, sample(receipt)).await;
        let path = format!("/api/returns/{}", first["id"]);
        let before = owner.get_json(&path).await;
        damage_the_document(&installation, Some(damaged));

        assert_eq!(refusal(accept(&owner, &path).await, 422).await, said);

        assert_eq!(owner.get_json(&path).await, before, "{said}");
    }
}

#[tokio::test]
async fn reading_again_needs_a_signed_in_person() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "warehouse_receipt.html";
    let first = import(&owner, membership, name, sample(name)).await;
    let path = format!("/api/purchases/{}", first["id"]);

    let refused = accept(&installation.visitor(), &path).await;

    assert_eq!(refused.status(), 401);
}
#[tokio::test]
async fn the_page_of_an_imported_purchase_offers_to_read_it_again_and_warns_first() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;
    let (purchase, a_return) = bought_and_returned(&member, membership).await;
    let typed = warehouse_purchase(membership, "2026-01-15", &[("1234567", "Olive Oil", 2)]);
    let typed = member.post("/api/purchases").json(&typed).send().await;
    let typed = body(typed.unwrap(), 201).await;
    let path = format!("/purchases/{}", purchase["id"]);
    let read_again = format!("{path}/read-again");
    let offers = |page: &Page| page.texts("form[action$='/read-again'] button");

    // One typed by hand has no document to read again.
    let page = Page::open(&member, &format!("/purchases/{}", typed["id"])).await;
    assert_eq!(offers(&page), Vec::<String>::new());

    let page = Page::open(&member, &path).await;
    assert_eq!(offers(&page), ["Read Again"]);
    let warning = page.submit(&member, &read_again, &[]).await;
    assert_eq!(warning.status, 409);
    assert_eq!(warning.texts("h1"), ["Read the Purchase Again?"]);
    assert_eq!(
        warning.texts("main li"),
        [
            "The corrections that people made to the purchase",
            "Confirmed matches, which become Unmatched: 2",
            "Matches of returns in Trash, which do not come back when you restore the return: 0",
            "Price Adjustments: 0",
        ]
    );
    assert_eq!(warning.links("main a.btn"), [path.as_str()]);
    // Nothing has changed yet.
    let api = format!("/api{path}");
    assert_eq!(member.get_json(&api).await, purchase);

    let again = warning
        .submit(&member, &read_again, &[("accept", "true")])
        .await;
    assert_eq!(again.status, 200);
    assert_eq!(again.path, path);
    assert_ne!(
        member.get_json(&api).await["lines"][0]["id"],
        purchase["lines"][0]["id"]
    );

    // The same for a return, which has no Price Adjustments.
    let path = format!("/returns/{}", a_return["id"]);
    let read_again = format!("{path}/read-again");
    let page = Page::open(&member, &path).await;
    assert_eq!(offers(&page), ["Read Again"]);
    let warning = page.submit(&member, &read_again, &[]).await;
    assert_eq!(warning.status, 409);
    assert_eq!(warning.texts("h1"), ["Read the Return Again?"]);
    assert_eq!(
        warning.texts("main li"),
        [
            "The corrections that people made to the return",
            "Confirmed matches, which become Unmatched: 0",
            "Matches of purchases in Trash, which do not come back when you restore the purchase: 0",
        ]
    );
    let again = warning
        .submit(&member, &read_again, &[("accept", "true")])
        .await;
    assert_eq!(again.status, 200);
    assert_eq!(again.path, path);

    // What Corg finds when it cannot read the document is said on the
    // page of the return, which stays as it is.
    fs::remove_dir_all(installation.data.path().join("documents")).unwrap();
    let refused = again.submit(&member, &read_again, &[]).await;
    assert_eq!(refused.status, 422);
    assert_eq!(
        refused.texts(".error"),
        [
            "The file of the document that Corg read this return from is not in the document folder. Corg changed nothing."
        ]
    );
    assert_eq!(offers(&refused), ["Read Again"]);
}
