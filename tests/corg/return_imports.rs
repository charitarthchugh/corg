//! Importing a return from the receipt of a return.

use reqwest::Response;
use serde_json::{Value, json};

use crate::support::{Installation, Visitor, return_receipt_with_wrong_total, sample, upload};

/// What a sample is expected to be read as, written beside it by hand.
fn expected(name: &str) -> Value {
    serde_json::from_slice(&sample(&format!("{name}.json"))).unwrap()
}

/// Imports a document that Corg has not seen and returns the whole answer.
async fn import(person: &Visitor, membership: i64, name: &str, contents: Vec<u8>) -> Value {
    let response = upload(person, membership, name, contents).await;
    assert_eq!(response.status(), 201, "{name}");
    let imported: Value = response.json().await.unwrap();
    assert_eq!(imported["outcome"], "imported", "{name}");
    imported
}

/// Imports a sample receipt of a return and returns the return.
async fn import_return(person: &Visitor, membership: i64, name: &str) -> Value {
    let mut imported = import(person, membership, name, sample(name)).await;
    assert!(imported.get("purchase").is_none(), "{name}");
    imported["return"].take()
}

/// Text without its spaces and line breaks. A name read from a PDF can
/// differ from the printed one in its spaces.
fn squeezed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[tokio::test]
async fn uploading_the_sample_return_receipt_creates_the_return_and_its_lines() {
    let expected = expected("warehouse_return_receipt");
    for document in [
        "warehouse_return_receipt.html",
        "warehouse_return_receipt.pdf",
    ] {
        let installation = Installation::with_owner().await;
        let member = installation.member("Sam").await;
        let membership = member.add_membership("Gold Star").await;

        let a_return = import_return(&member, membership, document).await;

        assert_eq!(a_return["returned_on"], expected["date"], "{document}");
        assert_eq!(
            a_return["receipt_number"], expected["receipt_number"],
            "{document}"
        );
        // The sample gives back 6.99 and 23.99, and 33.20 with the tax.
        assert_eq!(a_return["refund_total_cents"], 3320, "{document}");
        assert_eq!(a_return["membership"]["name"], "Gold Star", "{document}");
        assert_eq!(a_return["added_by"], "Sam", "{document}");
        assert_eq!(a_return["needs_review"], false, "{document}");
        let lines = a_return["lines"].as_array().unwrap();
        let expected_lines = expected["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2, "{document}");
        for (line, expected) in lines.iter().zip(expected_lines) {
            let item = &expected["item_number"];
            assert_eq!(&line["product"]["item_number"], item, "{document}");
            assert_eq!(line["quantity"], expected["quantity"], "{document} {item}");
            assert_eq!(
                line["refund_cents"], expected["price_cents"],
                "{document} {item}"
            );
            assert_eq!(
                squeezed(line["product"]["name"].as_str().unwrap()),
                squeezed(expected["name"].as_str().unwrap()),
                "{document} {item}"
            );
        }

        let opened = member
            .get_json(&format!("/api/returns/{}", a_return["id"]))
            .await;
        assert_eq!(opened, a_return, "{document}");
        let returns = member.get_json("/api/returns").await;
        assert_eq!(returns.as_array().unwrap().len(), 1, "{document}");
        assert_eq!(returns[0]["id"], a_return["id"], "{document}");
        // A return is not a purchase.
        assert_eq!(member.get_json("/api/purchases").await, json!([]));
    }
}

/// How many of an item number are Kept.
async fn kept(person: &Visitor, item_number: &str) -> i64 {
    let kept = person.get_json("/api/kept").await;
    let product = kept
        .as_array()
        .unwrap()
        .iter()
        .find(|kept| kept["product"]["item_number"] == item_number);
    product.map_or(0, |kept| kept["kept_quantity"].as_i64().unwrap())
}

/// The purchase line of an item number on a purchase.
fn line_of<'a>(purchase: &'a Value, item_number: &str) -> &'a Value {
    let lines = purchase["lines"].as_array().unwrap();
    lines
        .iter()
        .find(|line| line["product"]["item_number"] == item_number)
        .unwrap()
}

/// Asks to confirm that a return line's goods came from a purchase line.
async fn confirm(
    person: &Visitor,
    a_return: &Value,
    line: usize,
    purchase_line: &Value,
) -> Response {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][line]["id"]
    );
    person
        .put(&path)
        .json(&json!({ "purchase_line_id": purchase_line["id"] }))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn corg_recognises_whether_an_uploaded_document_is_a_purchase_or_a_return() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    for (purchase, a_return) in [
        ("warehouse_receipt.html", "warehouse_return_receipt.pdf"),
        (
            "warehouse_receipt_discounts.pdf",
            "warehouse_return_receipt.html",
        ),
    ] {
        let imported = import(&owner, membership, purchase, sample(purchase)).await;
        assert_eq!(imported["purchase"]["kind"], "warehouse", "{purchase}");
        assert!(imported.get("return").is_none(), "{purchase}");

        let response = upload(&owner, membership, a_return, sample(a_return)).await;
        let imported: Value = response.json().await.unwrap();
        assert_eq!(
            imported["return"]["returned_on"], "2026-11-14",
            "{a_return}"
        );
        assert!(imported.get("purchase").is_none(), "{a_return}");
    }

    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        owner
            .get_json("/api/returns")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn every_imported_return_line_starts_unmatched_and_changes_nothing_that_is_kept() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // The sample return takes back goods bought on this receipt: the bath
    // tissue, and one of the two almond milks.
    let name = "warehouse_receipt.html";
    let purchase = import(&owner, membership, name, sample(name)).await["purchase"].take();
    let kept_before = owner.get_json("/api/kept").await;
    assert_eq!(kept(&owner, "9000103").await, 2);

    let a_return = import_return(&owner, membership, "warehouse_return_receipt.html").await;

    for line in a_return["lines"].as_array().unwrap() {
        assert_eq!(line["purchase_line"], Value::Null);
    }
    assert_eq!(owner.get_json("/api/kept").await, kept_before);
    let unmatched = owner.get_json("/api/return-lines/unmatched").await;
    let unmatched: Vec<&Value> = unmatched.as_array().unwrap().iter().collect();
    assert_eq!(unmatched.len(), 2);
    assert_eq!(unmatched[0]["id"], a_return["lines"][0]["id"]);
    assert_eq!(unmatched[1]["id"], a_return["lines"][1]["id"]);
    assert_eq!(unmatched[0]["return"]["id"], a_return["id"]);

    // Only a person's confirmation matches a line, and then it counts.
    let almond_milk = line_of(&purchase, "9000103").clone();
    let confirmed = confirm(&owner, &a_return, 0, &almond_milk).await;
    assert_eq!(confirmed.status(), 200);
    assert_eq!(kept(&owner, "9000103").await, 1);
    assert_eq!(kept(&owner, "9000201").await, 1);
}

#[tokio::test]
async fn a_return_that_does_not_add_up_needs_review_and_cannot_change_kept_until_approved() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "warehouse_receipt.html";
    let purchase = import(&owner, membership, name, sample(name)).await["purchase"].take();
    let bath_tissue = line_of(&purchase, "9000201");
    let nothing_to_review = json!({ "purchases": [], "returns": [] });
    assert_eq!(owner.get_json("/api/needs-review").await, nothing_to_review);

    let imported = import(
        &member,
        membership,
        "wrong_total.html",
        return_receipt_with_wrong_total(),
    )
    .await;

    let a_return = &imported["return"];
    assert_eq!(a_return["needs_review"], true);
    assert_eq!(
        a_return["review_note"],
        "The sum of the subtotal and the tax is $33.20, but the receipt shows a total of $35.20: $2.00 more."
    );
    assert_eq!(a_return["refund_total_cents"], 3520);
    assert_eq!(a_return["lines"].as_array().unwrap().len(), 2);
    let review = owner.get_json("/api/needs-review").await;
    assert_eq!(review["purchases"], json!([]));
    assert_eq!(review["returns"].as_array().unwrap().len(), 1);
    assert_eq!(review["returns"][0]["id"], a_return["id"]);
    assert_eq!(review["returns"][0]["review_note"], a_return["review_note"]);
    assert_eq!(
        owner.get_json("/api/returns").await[0]["needs_review"],
        true
    );

    // Its lines cannot be matched, so they cannot lower what is Kept.
    let refused = confirm(&owner, a_return, 1, bath_tissue).await;
    assert_eq!(refused.status(), 422);
    let refused: Value = refused.json().await.unwrap();
    let message = refused["error"].as_str().unwrap();
    assert!(message.contains("return Needs Review"), "{message}");
    assert_eq!(kept(&owner, "9000201").await, 1);
    let opened = owner
        .get_json(&format!("/api/returns/{}", a_return["id"]))
        .await;
    assert_eq!(opened["lines"][1]["purchase_line"], Value::Null);

    let approve = format!("/api/returns/{}/approve", a_return["id"]);
    let approved = member.post(&approve).send().await.unwrap();
    assert_eq!(approved.status(), 200);
    let approved: Value = approved.json().await.unwrap();
    assert_eq!(approved["needs_review"], false);
    assert_eq!(approved["review_note"], Value::Null);
    assert_eq!(owner.get_json("/api/needs-review").await, nothing_to_review);
    // Approving does not match anything by itself.
    assert_eq!(kept(&owner, "9000201").await, 1);

    let confirmed = confirm(&owner, a_return, 1, bath_tissue).await;
    assert_eq!(confirmed.status(), 200);
    assert_eq!(kept(&owner, "9000201").await, 0);
}

#[tokio::test]
async fn importing_the_same_return_again_creates_no_second_return() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let first = import_return(&owner, membership, "warehouse_return_receipt.html").await;

    // The same page again, and the same receipt printed to a PDF.
    for name in [
        "warehouse_return_receipt.html",
        "warehouse_return_receipt.pdf",
    ] {
        let again = upload(&member, membership, name, sample(name)).await;
        assert_eq!(again.status(), 200, "{name}");
        let again: Value = again.json().await.unwrap();
        assert_eq!(again["outcome"], "already_imported", "{name}");
        assert_eq!(again["return"], first, "{name}");
    }

    let returns = owner.get_json("/api/returns").await;
    assert_eq!(returns.as_array().unwrap().len(), 1);
    let unmatched = owner.get_json("/api/return-lines/unmatched").await;
    assert_eq!(unmatched.as_array().unwrap().len(), 2);
    let documents = owner
        .get_json(&format!("/api/returns/{}/documents", first["id"]))
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn the_uploaded_return_receipt_is_kept_as_a_document_of_the_return() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;

    for (name, media_type) in [
        ("warehouse_return_receipt.pdf", "application/pdf"),
        ("warehouse_return_receipt.html", "text/html"),
    ] {
        let installation = Installation::with_owner().await;
        let member = installation.member("Sam").await;
        let membership = member.add_membership("Gold Star").await;

        let a_return = import_return(&member, membership, name).await;

        let documents = member
            .get_json(&format!("/api/returns/{}/documents", a_return["id"]))
            .await;
        assert_eq!(documents.as_array().unwrap().len(), 1, "{name}");
        assert_eq!(documents[0]["name"], name);
        assert_eq!(documents[0]["media_type"], media_type);
        assert_eq!(documents[0]["return_id"], a_return["id"], "{name}");
        assert_eq!(documents[0]["added_by"], "Sam", "{name}");
    }

    let name = "warehouse_return_receipt.pdf";
    let a_return = import_return(&member, membership, name).await;
    let documents = member
        .get_json(&format!("/api/returns/{}/documents", a_return["id"]))
        .await;
    let file = member
        .get(&format!("/api/documents/{}/download", documents[0]["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.bytes().await.unwrap().to_vec(), sample(name));
}

#[tokio::test]
async fn approving_a_return_needs_a_signed_in_person_and_an_existing_return() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let stranger = installation.visitor();

    let refused = stranger
        .post("/api/returns/1/approve")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 401);
    let missing = owner.post("/api/returns/1/approve").send().await.unwrap();
    assert_eq!(missing.status(), 404);
}

#[tokio::test]
async fn an_imported_return_that_needs_review_can_be_corrected_and_then_approved() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let mut imported = import(
        &owner,
        membership,
        "wrong_total.html",
        return_receipt_with_wrong_total(),
    )
    .await;
    let a_return = imported["return"].take();
    assert_eq!(a_return["needs_review"], true);
    let line = |line: &Value, quantity: i64| {
        json!({
            "id": line["id"],
            "item_number": line["product"]["item_number"],
            "quantity": quantity,
            "refund_cents": line["refund_cents"],
        })
    };

    // The total was read wrongly, and so was the quantity of the first line.
    let path = format!("/api/returns/{}", a_return["id"]);
    let correction = json!({
        "returned_on": a_return["returned_on"],
        "membership_id": membership,
        "lines": [line(&a_return["lines"][0], 2), line(&a_return["lines"][1], 1)],
        "refund_total_cents": 3320,
    });
    let response = owner.put(&path).json(&correction).send().await.unwrap();

    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    assert_eq!(corrected["refund_total_cents"], 3320);
    assert_eq!(corrected["lines"][0]["quantity"], 2);
    assert_eq!(corrected["lines"][0]["id"], a_return["lines"][0]["id"]);
    assert_eq!(corrected["receipt_number"], a_return["receipt_number"]);
    // Correcting alone does not approve it.
    assert_eq!(corrected["needs_review"], true);
    assert_eq!(corrected["review_note"], a_return["review_note"]);

    let approve = format!("/api/returns/{}/approve", a_return["id"]);
    let approved = owner.post(&approve).send().await.unwrap();
    assert_eq!(approved.status(), 200);
    let approved: Value = approved.json().await.unwrap();
    assert_eq!(approved["needs_review"], false);
    assert_eq!(approved["lines"], corrected["lines"]);
}

#[tokio::test]
async fn an_imported_return_remembers_its_document_and_keeps_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let a_return = import_return(&owner, membership, "warehouse_return_receipt.pdf").await;

    let path = format!("/api/returns/{}", a_return["id"]);
    let documents = owner.get_json(&format!("{path}/documents")).await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    assert_eq!(a_return["read_from_document_id"], documents[0]["id"]);
    assert_eq!(
        owner.get_json(&path).await["read_from_document_id"],
        documents[0]["id"]
    );
    // A return entered by hand was read from no document, and says
    // nothing of one, as a purchase entered by hand does.
    let by_hand = json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [{ "item_number": "1", "name": "Oil", "quantity": 1, "refund_cents": 100 }],
        "refund_total_cents": 100,
    });
    let by_hand = owner.post("/api/returns").json(&by_hand).send().await;
    let by_hand: Value = by_hand.unwrap().json().await.unwrap();
    assert_eq!(by_hand["refund_total_cents"], 100);
    assert_eq!(by_hand.get("read_from_document_id"), None);
    let remove = owner.delete(&format!("/api/documents/{}", documents[0]["id"]));
    let refused = remove.send().await.unwrap();
    assert_eq!(refused.status(), 409);
    let refused: Value = refused.json().await.unwrap();
    assert_eq!(
        refused["error"],
        "This return was read from this document, so Corg keeps the document. To remove the document, delete the return."
    );
    assert_eq!(
        owner.get_json(&format!("{path}/documents")).await,
        documents
    );
}
