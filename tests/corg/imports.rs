//! Importing a Warehouse Purchase from a document, and Needs Review.

use std::fs;

use reqwest::{
    Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};

use crate::support::{Installation, Visitor, sample, upload};

/// What a sample is expected to be read as, written beside it by hand.
fn expected(name: &str) -> Value {
    serde_json::from_slice(&sample(&format!("{name}.json"))).unwrap()
}

/// Imports a sample document that Corg has not seen and returns the purchase.
async fn import(person: &Visitor, membership: i64, name: &str) -> Value {
    let response = upload(person, membership, name, sample(name)).await;
    assert_eq!(response.status(), 201, "{name}");
    let mut imported: Value = response.json().await.unwrap();
    assert_eq!(imported["outcome"], "imported", "{name}");
    imported["purchase"].take()
}

/// Text without its spaces and line breaks. A name read from a PDF can
/// differ from the printed one in its spaces.
fn squeezed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Checks a purchase against the expected result of the sample it was read from.
fn assert_is_the_sample(purchase: &Value, expected: &Value, document: &str) {
    assert_eq!(purchase["kind"], "warehouse", "{document}");
    assert_eq!(purchase["purchased_on"], expected["date"], "{document}");
    assert_eq!(purchase["warehouse"], expected["warehouse"], "{document}");
    assert_eq!(
        purchase["receipt_number"], expected["receipt_number"],
        "{document}"
    );
    assert_eq!(purchase["order_discount_cents"], 0, "{document}");
    assert_eq!(purchase["tax_cents"], expected["tax_cents"], "{document}");
    assert_eq!(
        purchase["total_cents"], expected["total_cents"],
        "{document}"
    );
    let lines = purchase["lines"].as_array().unwrap();
    let expected_lines = expected["lines"].as_array().unwrap();
    assert_eq!(lines.len(), expected_lines.len(), "{document}");
    for (line, expected) in lines.iter().zip(expected_lines) {
        let item = &expected["item_number"];
        assert_eq!(&line["product"]["item_number"], item, "{document}");
        assert_eq!(line["quantity"], expected["quantity"], "{document} {item}");
        assert_eq!(
            line["price_cents"], expected["price_cents"],
            "{document} {item}"
        );
        assert_eq!(
            line["discount_cents"], expected["discount_cents"],
            "{document} {item}"
        );
        assert_eq!(
            squeezed(line["product"]["name"].as_str().unwrap()),
            squeezed(expected["name"].as_str().unwrap()),
            "{document} {item}"
        );
    }
}

#[tokio::test]
async fn uploading_the_saved_page_of_a_warehouse_receipt_creates_the_purchase() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;

    let purchase = import(&member, membership, "warehouse_receipt.html").await;

    assert_is_the_sample(
        &purchase,
        &expected("warehouse_receipt"),
        "warehouse_receipt.html",
    );
    assert_eq!(purchase["lines"][0]["product"]["name"], "KS ORG EGGS");
    assert_eq!(purchase["membership"]["name"], "Gold Star");
    assert_eq!(purchase["added_by"], "Sam");
    assert_eq!(purchase["needs_review"], false);

    let opened = member
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(opened, purchase);
    let purchases = member.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(purchases[0]["id"], purchase["id"]);
    assert_eq!(purchases[0]["needs_review"], false);
}

#[tokio::test]
async fn each_sample_receipt_imports_as_its_expected_result_from_a_page_and_from_a_pdf() {
    for name in ["warehouse_receipt", "warehouse_receipt_discounts"] {
        for extension in ["html", "pdf"] {
            let document = format!("{name}.{extension}");
            let installation = Installation::with_owner().await;
            let owner = installation.owner().await;
            let membership = owner.add_membership("Gold Star").await;

            let purchase = import(&owner, membership, &document).await;

            assert_is_the_sample(&purchase, &expected(name), &document);
            assert_eq!(purchase["needs_review"], false, "{document}");
        }
    }
}

#[tokio::test]
async fn a_discount_line_is_taken_off_the_purchase_line_it_names() {
    for document in [
        "warehouse_receipt_discounts.html",
        "warehouse_receipt_discounts.pdf",
    ] {
        let installation = Installation::with_owner().await;
        let owner = installation.owner().await;
        let membership = owner.add_membership("Gold Star").await;

        let purchase = import(&owner, membership, document).await;

        // The receipt prints "374872 / 5331 4.00-" under ORG CLASSICO at
        // 12.79, and discounts for 1984539 and 1876344 the same way.
        let lines = purchase["lines"].as_array().unwrap();
        let discounted: Vec<(&str, i64, i64)> = lines
            .iter()
            .filter(|line| line["discount_cents"] != 0)
            .map(|line| {
                (
                    line["product"]["item_number"].as_str().unwrap(),
                    line["discount_cents"].as_i64().unwrap(),
                    line["price_paid_cents"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            discounted,
            [
                ("5331", 400, 879),
                ("1984539", 660, 2639),
                ("1876344", 370, 1029)
            ],
            "{document}"
        );
        // A discount is not a purchase line of its own.
        assert_eq!(lines.len(), 17, "{document}");
        let paid: i64 = lines
            .iter()
            .map(|line| line["price_paid_cents"].as_i64().unwrap())
            .sum();
        assert_eq!(paid, 20180, "{document}");
    }
}

#[tokio::test]
async fn the_uploaded_pdf_is_kept_as_a_document_of_the_purchase() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;

    let purchase = import(&member, membership, "warehouse_receipt.pdf").await;

    let documents = member
        .get_json(&format!("/api/purchases/{}/documents", purchase["id"]))
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    assert_eq!(documents[0]["name"], "warehouse_receipt.pdf");
    assert_eq!(documents[0]["media_type"], "application/pdf");
    assert_eq!(documents[0]["added_by"], "Sam");
    let file = member
        .get(&format!("/api/documents/{}/download", documents[0]["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(
        file.bytes().await.unwrap().to_vec(),
        sample("warehouse_receipt.pdf")
    );
}

/// A made-up token of the shape sites keep a login in.
const TOKEN: &str = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJub2JvZHkifQ.bm90LWEtcmVhbC1zaWduYXR1cmU";

/// The sample page as a browser might save it while signed in: with
/// scripts and with login tokens in several places.
fn page_with_tokens() -> Vec<u8> {
    let page = String::from_utf8(sample("warehouse_receipt.html")).unwrap();
    let head = format!(
        r#"<head><meta name="csrf-token" content="made-up-csrf-value">
<script>window.__STATE__ = {{"idToken": "{TOKEN}", "clientSecret": "made-up-script-value"}};</script>"#
    );
    let body = format!(
        r#"<body onload="alert(1)">
<input type="hidden" name="authToken" value="made-up-field-value">
<div data-auth-token="made-up-attribute-value" data-api="Bearer made-up-bearer-value">{TOKEN}</div>
<a href="https://www.costco.com/?id_token={TOKEN}">Account</a>
<a href="https://www.costco.com/OrderStatusCmd?orderId=123&amp;access_token=made-up-link-value&amp;page=2">Orders</a>
<a href="https://www.costco.com/#session_id=made-up-fragment-value">Home</a>
<div data-state='{{"idToken":"made-up-json-value","page":2,"user":{{"name":"Robin","refreshToken":"made-up-nested-value"}},"auth":{{"t":"made-up-object-value"}}}}'></div>
<div data-config="apiKey=made-up-key-value; theme=dark"></div>
<p>Signed in with session_id=made-up-text-value until tomorrow.</p>
<p>See https://www.costco.com/callback?code=1&amp;sessionToken=made-up-text-url-value for more.</p>
<pre>{{"accessToken": "made-up-pre-value", "items": 3}}</pre>
<!-- clientSecret: made-up-comment-value -->
<script src="https://example.com/app.js"></script>"#
    );
    let page = page
        .replacen("<head>", &head, 1)
        .replacen("<body>", &body, 1);
    assert!(page.contains("made-up-csrf-value") && page.contains("made-up-field-value"));
    page.into_bytes()
}

#[tokio::test]
async fn a_saved_page_is_kept_without_its_scripts_and_login_tokens_and_is_never_shown_as_a_page() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let response = upload(&owner, membership, "receipt.html", page_with_tokens()).await;
    assert_eq!(response.status(), 201);
    let imported: Value = response.json().await.unwrap();
    let purchase = &imported["purchase"];
    assert_is_the_sample(purchase, &expected("warehouse_receipt"), "with tokens");

    let documents = owner
        .get_json(&format!("/api/purchases/{}/documents", purchase["id"]))
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    assert_eq!(documents[0]["name"], "receipt.html");
    assert_eq!(documents[0]["media_type"], "text/html");

    for which in ["file", "download"] {
        let file = owner
            .get(&format!("/api/documents/{}/{which}", documents[0]["id"]))
            .send()
            .await
            .unwrap();
        assert_eq!(file.status(), 200);
        // A browser shows it as text and does not guess that it is a page.
        let headers = file.headers().clone();
        assert_eq!(headers["content-type"], "text/plain; charset=utf-8");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'none'; sandbox"
        );
        let kept = file.text().await.unwrap();
        // What was read is still there to check.
        assert!(kept.contains("21099920100422611071815"));
        assert!(kept.contains("KS ORG EGGS"));
        // What is beside a token and is not one stays.
        for harmless in [
            "orderId=123",
            "page=2",
            "theme=dark",
            "Robin",
            "until tomorrow",
        ] {
            assert!(kept.contains(harmless), "the kept page lost {harmless}");
        }
        for secret in [
            TOKEN,
            "eyJ",
            "made-up-csrf-value",
            "made-up-script-value",
            "made-up-field-value",
            "made-up-attribute-value",
            "made-up-bearer-value",
            "made-up-link-value",
            "made-up-fragment-value",
            "made-up-json-value",
            "made-up-nested-value",
            "made-up-object-value",
            "made-up-key-value",
            "made-up-text-value",
            "made-up-text-url-value",
            "made-up-pre-value",
            "made-up-comment-value",
            "<script",
            "example.com/app.js",
        ] {
            assert!(!kept.contains(secret), "the kept page has {secret}");
        }
    }

    // The file on the server holds none of it either.
    let folder = installation.data.path().join("documents");
    let files: Vec<_> = fs::read_dir(folder).unwrap().collect();
    assert_eq!(files.len(), 1);
    let stored = fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
    assert!(!stored.contains("eyJ") && !stored.contains("made-up"));
}

/// The item numbers of the products the household has Kept some of.
async fn kept_items(person: &Visitor) -> Vec<String> {
    let kept = person.get_json("/api/kept").await;
    let mut items: Vec<String> = kept
        .as_array()
        .unwrap()
        .iter()
        .map(|kept| kept["product"]["item_number"].as_str().unwrap().to_owned())
        .collect();
    items.sort();
    items
}

async fn needing_review(person: &Visitor) -> Vec<Value> {
    let list = person.get_json("/api/needs-review").await;
    list["purchases"].as_array().unwrap().clone()
}

#[tokio::test]
async fn a_receipt_that_does_not_add_up_needs_review_and_says_why() {
    for document in [
        "warehouse_receipt_wrong_total.html",
        "warehouse_receipt_wrong_total.pdf",
    ] {
        let installation = Installation::with_owner().await;
        let owner = installation.owner().await;
        let membership = owner.add_membership("Gold Star").await;

        let purchase = import(&owner, membership, document).await;

        // What was read is recorded as printed, wrong as it is.
        assert_is_the_sample(
            &purchase,
            &expected("warehouse_receipt_wrong_total"),
            document,
        );
        assert_eq!(purchase["needs_review"], true, "{document}");
        // Its lines come to 46.47, but it prints a subtotal of 48.47.
        let note = purchase["review_note"].as_str().unwrap();
        for amount in ["$46.47", "$48.47", "$2.00 more"] {
            assert!(note.contains(amount), "{document}: {note}");
        }

        let opened = owner
            .get_json(&format!("/api/purchases/{}", purchase["id"]))
            .await;
        assert_eq!(opened["needs_review"], true, "{document}");
        assert_eq!(opened["review_note"], purchase["review_note"]);
        let purchases = owner.get_json("/api/purchases").await;
        assert_eq!(purchases[0]["needs_review"], true, "{document}");
    }
}

#[tokio::test]
async fn the_needs_review_list_shows_every_purchase_that_needs_review_and_no_other() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    assert_eq!(needing_review(&member).await, Vec::<Value>::new());

    import(&owner, membership, "warehouse_receipt.html").await;
    let wrong = import(&owner, membership, "warehouse_receipt_wrong_total.html").await;

    let list = needing_review(&member).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], wrong["id"]);
    assert_eq!(list[0]["kind"], "warehouse");
    assert_eq!(list[0]["purchased_on"], "2026-11-21");
    assert_eq!(list[0]["warehouse"], "SYNTHVILLE #999");
    assert_eq!(list[0]["total_cents"], 5013);
    assert_eq!(list[0]["review_note"], wrong["review_note"]);
}

#[tokio::test]
async fn a_purchase_that_needs_review_is_not_kept_until_a_person_approves_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;

    // One receipt adds up and counts at once. The other does not.
    import(&owner, membership, "warehouse_receipt.html").await;
    let counted = ["9000101", "9000102", "9000103", "9000104", "9000201"];
    assert_eq!(kept_items(&member).await, counted);
    let wrong = import(&owner, membership, "warehouse_receipt_wrong_total.html").await;
    assert_eq!(kept_items(&member).await, counted);
    let path = format!("/api/purchases/{}", wrong["id"]);

    // A Member corrects it: the discount on the paper towels was 2.00.
    let lines: Vec<Value> = wrong["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let towels = line["product"]["item_number"] == "9000202";
            json!({
                "id": line["id"],
                "item_number": line["product"]["item_number"],
                "quantity": line["quantity"],
                "price_cents": line["price_cents"],
                "discount_cents": if towels { json!(200) } else { line["discount_cents"].clone() },
            })
        })
        .collect();
    let corrected = member
        .put(&path)
        .json(&json!({
            "purchased_on": "2026-11-21",
            "warehouse": "SYNTHVILLE #999",
            "membership_id": membership,
            "lines": lines,
            "tax_cents": 166,
            "total_cents": 5013,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(corrected.status(), 200);
    let corrected: Value = corrected.json().await.unwrap();
    assert_eq!(corrected["lines"][2]["discount_cents"], 200);
    // Correcting is not approving.
    assert_eq!(corrected["needs_review"], true);
    assert_eq!(kept_items(&member).await, counted);
    assert_eq!(needing_review(&member).await.len(), 1);

    let approved = member
        .post(&format!("{path}/approve"))
        .send()
        .await
        .unwrap();
    assert_eq!(approved.status(), 200);
    let approved: Value = approved.json().await.unwrap();
    assert_eq!(approved["id"], wrong["id"]);
    assert_eq!(approved["needs_review"], false);
    assert_eq!(approved["review_note"], Value::Null);
    assert_eq!(approved["lines"][2]["discount_cents"], 200);

    assert_eq!(member.get_json(&path).await["needs_review"], false);
    assert_eq!(needing_review(&member).await, Vec::<Value>::new());
    assert_eq!(
        kept_items(&member).await,
        [
            "9000101", "9000102", "9000103", "9000104", "9000105", "9000201", "9000202"
        ]
    );
    let eggs = member.get_json("/api/kept").await;
    let eggs = eggs
        .as_array()
        .unwrap()
        .iter()
        .find(|kept| kept["product"]["item_number"] == "9000101")
        .unwrap()
        .clone();
    assert_eq!(eggs["kept_quantity"], 2);
}

#[tokio::test]
async fn importing_and_reviewing_need_a_signed_in_person_and_an_existing_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let stranger = installation.visitor();

    let name = "warehouse_receipt.html";
    let refused = upload(&stranger, membership, name, sample(name)).await;
    assert_eq!(refused.status(), 401);
    let refused = stranger.get("/api/needs-review").send().await.unwrap();
    assert_eq!(refused.status(), 401);
    let refused = stranger
        .post("/api/purchases/1/approve")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 401);
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));

    let missing = owner.post("/api/purchases/1/approve").send().await.unwrap();
    assert_eq!(missing.status(), 404);
}

#[tokio::test]
async fn importing_the_same_receipt_again_creates_no_second_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let first = import(&owner, membership, "warehouse_receipt.html").await;

    // The same page again, and the same receipt printed to a PDF.
    for name in ["warehouse_receipt.html", "warehouse_receipt.pdf"] {
        let again = upload(&member, membership, name, sample(name)).await;
        assert_eq!(again.status(), 200, "{name}");
        let again: Value = again.json().await.unwrap();
        assert_eq!(again["outcome"], "already_imported", "{name}");
        assert_eq!(again["purchase"], first, "{name}");
    }

    let purchases = owner.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    let documents = owner
        .get_json(&format!("/api/purchases/{}/documents", first["id"]))
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    let eggs = owner.get_json("/api/kept").await;
    assert_eq!(eggs.as_array().unwrap().len(), 5);
    assert_eq!(eggs[0]["kept_quantity"], 1);
}

#[tokio::test]
async fn importing_a_receipt_again_leaves_a_persons_corrections_and_approval_alone() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let other_membership = owner.add_membership("Executive").await;
    let name = "warehouse_receipt_wrong_total.html";
    let imported = import(&owner, membership, name).await;
    let path = format!("/api/purchases/{}", imported["id"]);

    let corrected = owner
        .put(&path)
        .json(&json!({
            "purchased_on": "2026-11-22",
            "warehouse": "Synthville",
            "membership_id": other_membership,
            "lines": [
                { "id": imported["lines"][0]["id"], "item_number": "9000101", "quantity": 3, "price_cents": 2847 },
            ],
            "tax_cents": 0,
            "total_cents": 2847,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(corrected.status(), 200);
    let approved = owner.post(&format!("{path}/approve")).send().await.unwrap();
    assert_eq!(approved.status(), 200);
    let approved: Value = approved.json().await.unwrap();

    let again = upload(&owner, membership, name, sample(name)).await;
    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "already_imported");
    assert_eq!(again["purchase"], approved);

    let now = owner.get_json(&path).await;
    assert_eq!(now["purchased_on"], "2026-11-22");
    assert_eq!(now["warehouse"], "Synthville");
    assert_eq!(now["membership"]["name"], "Executive");
    assert_eq!(now["lines"].as_array().unwrap().len(), 1);
    assert_eq!(now["lines"][0]["quantity"], 3);
    assert_eq!(now["total_cents"], 2847);
    assert_eq!(now["needs_review"], false);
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

/// A PNG of one white pixel.
const PNG: [u8; 69] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xFF, 0xFF, 0x3F,
    0x00, 0x05, 0xFE, 0x02, 0xFE, 0x0D, 0xEF, 0x46, 0xB8, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[tokio::test]
async fn a_document_that_cannot_be_read_says_why_and_offers_entry_by_hand() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let unreadable: [(&str, Vec<u8>, &str); 5] = [
        // A PDF that is not a PDF inside.
        (
            "damaged.pdf",
            b"%PDF-1.7 and then nothing a PDF has".to_vec(),
            "could not read this PDF",
        ),
        // Costco documents without a warehouse receipt in them.
        (
            "orders.html",
            sample("online_order_list.html"),
            "did not find a warehouse receipt",
        ),
        (
            "list.html",
            sample("warehouse_purchase_list.html"),
            "open the receipt with View Receipt",
        ),
        // A photo, while photo reading is not set up.
        (
            "pixel.png",
            PNG.to_vec(),
            "the photo-reading models are not installed",
        ),
        (
            "notes.txt",
            b"eggs, bananas, almond milk".to_vec(),
            "not a PDF, a saved Costco page, or a JPEG or PNG photo",
        ),
    ];
    for (name, contents, why) in unreadable {
        let response = upload(&owner, membership, name, contents).await;
        assert_eq!(response.status(), 422, "{name}");
        let body: Value = response.json().await.unwrap();
        let message = body["error"].as_str().unwrap();
        assert!(message.contains(why), "{name}: {message}");
        assert!(message.contains("enter it by hand"), "{name}: {message}");
        assert_eq!(body["enter_by_hand"], "/purchases/new", "{name}");
    }

    // Nothing was recorded or kept.
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
    assert!(!installation.data.path().join("documents").exists());
}

#[tokio::test]
async fn an_import_is_made_on_the_chosen_membership_or_the_only_one() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let name = "warehouse_receipt.html";
    let without_membership = || async {
        let file = Part::bytes(sample(name)).file_name(name);
        owner
            .post("/api/imports")
            .multipart(Form::new().part("file", file))
            .send()
            .await
            .unwrap()
    };
    let refusal = |response: Response| async {
        assert_eq!(response.status(), 422);
        let body: Value = response.json().await.unwrap();
        body["error"].as_str().unwrap().to_owned()
    };

    let message = refusal(without_membership().await).await;
    assert_eq!(message, "Select the membership of the purchase.");
    let gold_star = owner.add_membership("Gold Star").await;
    let message = refusal(upload(&owner, gold_star + 1, name, sample(name)).await).await;
    assert_eq!(message, "Select one of the household's memberships.");
    let message = refusal(upload(&owner, gold_star, "empty.pdf", Vec::new()).await).await;
    assert_eq!(message, "Select a file to import.");
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));

    // With one membership there is nothing to choose.
    let imported = without_membership().await;
    assert_eq!(imported.status(), 201);
    let imported: Value = imported.json().await.unwrap();
    assert_eq!(imported["purchase"]["membership"]["name"], "Gold Star");

    owner.add_membership("Executive").await;
    let other = "warehouse_receipt_discounts.html";
    let file = Part::bytes(sample(other)).file_name(other);
    let response = owner
        .post("/api/imports")
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    let message = refusal(response).await;
    assert_eq!(message, "Select the membership of the purchase.");
}

#[tokio::test]
async fn an_import_whose_document_cannot_be_written_records_nothing() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // A file where the document folder belongs.
    let in_the_way = installation.data.path().join("documents");
    fs::write(&in_the_way, b"").unwrap();
    let receipt = "warehouse_receipt.pdf";

    let failed = upload(&owner, membership, receipt, sample(receipt)).await;

    assert_eq!(failed.status(), 500);
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
    // Corg does not take the receipt for one it has: the person imports again.
    fs::remove_file(in_the_way).unwrap();
    let purchase = import(&owner, membership, receipt).await;
    let documents = owner
        .get_json(&format!("/api/purchases/{}/documents", purchase["id"]))
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    let folder = installation.data.path().join("documents");
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
}

#[tokio::test]
async fn an_imported_purchase_remembers_the_document_it_was_read_from() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let purchase = import(&owner, membership, "warehouse_receipt.pdf").await;

    let path = format!("/api/purchases/{}", purchase["id"]);
    let documents = owner.get_json(&format!("{path}/documents")).await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    assert_eq!(purchase["read_from_document_id"], documents[0]["id"]);
    let opened = owner.get_json(&path).await;
    assert_eq!(opened["read_from_document_id"], documents[0]["id"]);
    // A purchase entered by hand was read from no document.
    let by_hand = crate::support::warehouse_purchase(membership, "2026-01-15", &[("1", "Oil", 1)]);
    let by_hand = owner.post("/api/purchases").json(&by_hand).send().await;
    let by_hand: Value = by_hand.unwrap().json().await.unwrap();
    assert_eq!(by_hand["read_from_document_id"], Value::Null);
}

#[tokio::test]
async fn the_document_a_purchase_was_read_from_cannot_be_removed() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let receipt = sample("warehouse_receipt.pdf");
    let purchase = import(&owner, membership, "warehouse_receipt.pdf").await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    let read_from = format!("/api/documents/{}", purchase["read_from_document_id"]);
    let later = Part::bytes(receipt.clone()).file_name("again.pdf");
    let later = owner
        .post(&format!("{path}/documents"))
        .multipart(Form::new().part("file", later));
    let later: Value = later.send().await.unwrap().json().await.unwrap();

    let refused = owner.delete(&read_from).send().await.unwrap();

    assert_eq!(refused.status(), 409);
    let refused: Value = refused.json().await.unwrap();
    assert_eq!(
        refused["error"],
        "This purchase was read from this document, so Corg keeps the document. To remove the document, delete the purchase."
    );
    let documents = owner.get_json(&format!("{path}/documents")).await;
    assert_eq!(documents.as_array().unwrap().len(), 2);
    let file = owner
        .get(&format!("{read_from}/file"))
        .send()
        .await
        .unwrap();
    assert!(file.bytes().await.unwrap() == receipt);
    // A document that was attached later can still be removed.
    let removed = owner.delete(&format!("/api/documents/{}", later["id"]));
    assert_eq!(removed.send().await.unwrap().status(), 204);
}
