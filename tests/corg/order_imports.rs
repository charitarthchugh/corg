//! Importing an Online Order from its details page or a PDF of it, and
//! importing it again to update its progress.

use serde_json::{Value, json};

use crate::support::{Installation, Visitor, sample, upload};

/// What a sample is expected to be read as, written beside it by hand.
fn expected(name: &str) -> Value {
    serde_json::from_slice(&sample(&format!("{name}.json"))).unwrap()
}

/// Imports a document that Corg has not seen and returns the purchase.
async fn import(person: &Visitor, membership: i64, name: &str, contents: Vec<u8>) -> Value {
    let response = upload(person, membership, name, contents).await;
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

/// A line's whole quantity at one stage of progress.
fn all(quantity: &Value, stage: &str) -> Value {
    let mut progress = json!({ "ordered": 0, "shipped": 0, "delivered": 0, "cancelled": 0 });
    progress[stage] = quantity.clone();
    progress
}

/// Checks an Online Order against the expected result of the sample it was
/// read from.
fn assert_is_the_sample(purchase: &Value, expected: &Value, document: &str) {
    assert_eq!(purchase["kind"], "online", "{document}");
    assert_eq!(
        purchase["order_number"], expected["order_number"],
        "{document}"
    );
    assert_eq!(purchase["purchased_on"], expected["date"], "{document}");
    assert_eq!(purchase["warehouse"], Value::Null, "{document}");
    for amount in [
        "order_discount_cents",
        "shipping_cents",
        "fees_cents",
        "tax_cents",
        "total_cents",
    ] {
        assert_eq!(purchase[amount], expected[amount], "{document} {amount}");
    }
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
        assert_eq!(
            line["progress"],
            all(
                &expected["quantity"],
                expected["progress"].as_str().unwrap()
            ),
            "{document} {item}"
        );
    }
}

/// The item number and quantity of everything the household has Kept.
async fn kept(person: &Visitor) -> Vec<(String, i64)> {
    let kept = person.get_json("/api/kept").await;
    let mut items: Vec<(String, i64)> = kept
        .as_array()
        .unwrap()
        .iter()
        .map(|kept| {
            (
                kept["product"]["item_number"].as_str().unwrap().to_owned(),
                kept["kept_quantity"].as_i64().unwrap(),
            )
        })
        .collect();
    items.sort();
    items
}

#[tokio::test]
async fn uploading_the_saved_page_of_an_order_creates_the_online_order_with_its_lines_and_progress()
{
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;
    let name = "online_order_delivered.html";

    let purchase = import(&member, membership, name, sample(name)).await;

    assert_is_the_sample(&purchase, &expected("online_order_delivered"), name);
    assert_eq!(purchase["order_number"], "1000000001");
    assert_eq!(purchase["purchased_on"], "2026-10-05");
    assert_eq!(
        purchase["lines"][1]["product"]["name"],
        "Synthetic Organic Peanut Butter, 28 oz, 2-pack"
    );
    assert_eq!(
        purchase["lines"][1]["progress"],
        json!({ "ordered": 0, "shipped": 0, "delivered": 2, "cancelled": 0 })
    );
    assert_eq!(purchase["membership"]["name"], "Gold Star");
    assert_eq!(purchase["added_by"], "Sam");
    assert_eq!(purchase["needs_review"], false);

    let path = format!("/api/purchases/{}", purchase["id"]);
    assert_eq!(member.get_json(&path).await, purchase);
    let purchases = member.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(purchases[0]["order_number"], "1000000001");
    // Delivered goods are Kept.
    assert_eq!(
        kept(&member).await,
        [("9000201".to_owned(), 1), ("9000301".to_owned(), 2)]
    );
    // The page is kept as the order's document.
    let documents = member.get_json(&format!("{path}/documents")).await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
    assert_eq!(documents[0]["name"], name);
    assert_eq!(documents[0]["media_type"], "text/html");
}

#[tokio::test]
async fn each_sample_order_imports_as_its_expected_result_from_a_page_and_from_a_pdf() {
    for name in ["online_order_delivered", "online_order_in_progress"] {
        for extension in ["html", "pdf"] {
            let document = format!("{name}.{extension}");
            let installation = Installation::with_owner().await;
            let owner = installation.owner().await;
            let membership = owner.add_membership("Gold Star").await;

            let purchase = import(&owner, membership, &document, sample(&document)).await;

            assert_is_the_sample(&purchase, &expected(name), &document);
            assert_eq!(purchase["needs_review"], false, "{document}");
            assert_eq!(purchase["review_note"], Value::Null, "{document}");
        }
    }
}

#[tokio::test]
async fn lines_that_are_delivered_shipped_ordered_and_cancelled_are_each_read_as_that() {
    for document in [
        "online_order_in_progress.html",
        "online_order_in_progress.pdf",
    ] {
        let installation = Installation::with_owner().await;
        let owner = installation.owner().await;
        let membership = owner.add_membership("Gold Star").await;

        let purchase = import(&owner, membership, document, sample(document)).await;

        let progress: Vec<(&str, &Value)> = purchase["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| {
                (
                    line["product"]["item_number"].as_str().unwrap(),
                    &line["progress"],
                )
            })
            .collect();
        assert_eq!(
            progress,
            [
                ("9000201", &all(&json!(1), "delivered")),
                ("9100002", &all(&json!(2), "shipped")),
                ("9100003", &all(&json!(1), "ordered")),
                ("9100001", &all(&json!(1), "cancelled")),
            ],
            "{document}"
        );
        // The order prints a discount of 10.00 and shipping of 4.99.
        assert_eq!(purchase["order_discount_cents"], 1000, "{document}");
        assert_eq!(purchase["shipping_cents"], 499, "{document}");
        assert_eq!(purchase["total_cents"], 10562, "{document}");
        // Only what is Delivered is Kept.
        assert_eq!(
            kept(&owner).await,
            [("9000201".to_owned(), 1)],
            "{document}"
        );
    }
}

/// A sample page with some of its text replaced, each once.
fn edited(name: &str, replacements: &[(&str, &str)]) -> Vec<u8> {
    let mut page = String::from_utf8(sample(name)).unwrap();
    for (from, to) in replacements {
        assert!(page.contains(from), "{name} does not have {from}");
        page = page.replacen(from, to, 1);
    }
    page.into_bytes()
}

/// The order in progress as its page would show it some days later: the
/// water bottles have been delivered and the desk lamp has been shipped.
fn in_progress_later() -> Vec<u8> {
    edited(
        "online_order_in_progress.html",
        &[
            ("Shipped on 11/12/2026", "Delivered on 11/14/2026"),
            (
                "<li>3 of 3 Delivered</li>",
                "<li>3 of 3 Delivered November 14 completed</li>",
            ),
            ("Order Placed on 11/09/2026", "Shipped on 11/13/2026"),
            (
                "<li>2 of 3 Shipped</li>",
                "<li>2 of 3 Shipped November 13 completed</li>",
            ),
        ],
    )
}

/// The progress of each line of a purchase, in order.
fn progress_of(purchase: &Value) -> Vec<Value> {
    let lines = purchase["lines"].as_array().unwrap();
    lines.iter().map(|line| line["progress"].clone()).collect()
}

fn sentences(import: &Value, field: &str) -> Vec<String> {
    let sentences = import[field].as_array().unwrap();
    sentences
        .iter()
        .map(|sentence| sentence.as_str().unwrap().to_owned())
        .collect()
}

async fn documents_of(person: &Visitor, purchase: &Value) -> Vec<Value> {
    let path = format!("/api/purchases/{}/documents", purchase["id"]);
    person.get_json(&path).await.as_array().unwrap().clone()
}

#[tokio::test]
async fn importing_the_same_order_again_creates_no_second_one() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_in_progress.html";
    let first = import(&owner, membership, name, sample(name)).await;

    // The same page again, and the same page printed to a PDF.
    for name in [name, "online_order_in_progress.pdf"] {
        let again = upload(&member, membership, name, sample(name)).await;
        assert_eq!(again.status(), 200, "{name}");
        let again: Value = again.json().await.unwrap();
        assert_eq!(again["outcome"], "already_imported", "{name}");
        assert_eq!(again["purchase"], first, "{name}");
        assert_eq!(again["changed"], json!([]), "{name}");
        assert_eq!(again["left_alone"], json!([]), "{name}");
    }

    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(documents_of(&owner, &first).await.len(), 1);
    assert_eq!(kept(&owner).await, [("9000201".to_owned(), 1)]);
}

#[tokio::test]
async fn importing_an_order_again_later_moves_its_progress_on() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_in_progress.html";
    let first = import(&owner, membership, name, sample(name)).await;

    let again = upload(&member, membership, "later.html", in_progress_later()).await;

    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "updated");
    let updated = &again["purchase"];
    assert_eq!(updated["id"], first["id"]);
    assert_eq!(
        progress_of(updated),
        [
            all(&json!(1), "delivered"),
            all(&json!(2), "delivered"),
            all(&json!(1), "shipped"),
            all(&json!(1), "cancelled"),
        ]
    );
    // It says what it changed.
    let changed = sentences(&again, "changed");
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert!(changed[0].contains("9100002"), "{changed:?}");
    assert!(
        changed[0].contains("was 2 Shipped and is now 2 Delivered"),
        "{changed:?}"
    );
    assert!(changed[1].contains("9100003"), "{changed:?}");
    assert!(
        changed[1].contains("was 1 Ordered and is now 1 Shipped"),
        "{changed:?}"
    );
    assert_eq!(again["left_alone"], json!([]));

    // It is still the one order, and the rest of it is as it was.
    let path = format!("/api/purchases/{}", first["id"]);
    let opened = member.get_json(&path).await;
    assert_eq!(&opened, updated);
    assert_eq!(opened["added_by"], "Robin");
    assert_eq!(opened["total_cents"], first["total_cents"]);
    assert_eq!(
        member
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        kept(&member).await,
        [("9000201".to_owned(), 1), ("9100002".to_owned(), 2)]
    );
    // The newer page is kept beside the first.
    let documents = documents_of(&member, &first).await;
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[1]["name"], "later.html");
    assert_eq!(documents[1]["added_by"], "Sam");

    // The newer page once more has nothing left to change.
    let once_more = upload(&member, membership, "later.html", in_progress_later()).await;
    assert_eq!(once_more.status(), 200);
    let once_more: Value = once_more.json().await.unwrap();
    assert_eq!(once_more["outcome"], "already_imported");
    assert_eq!(once_more["purchase"], opened);
    assert_eq!(documents_of(&member, &first).await.len(), 2);
}

#[tokio::test]
async fn importing_an_older_document_of_an_order_never_moves_its_progress_back() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let first = import(&owner, membership, "later.html", in_progress_later()).await;

    // The page as it was saved some days before.
    let name = "online_order_in_progress.html";
    let again = upload(&owner, membership, name, sample(name)).await;

    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "already_imported");
    assert_eq!(again["purchase"], first);
    assert_eq!(again["changed"], json!([]));
    // It says what it left as it was, and why.
    let left_alone = sentences(&again, "left_alone");
    assert_eq!(left_alone.len(), 2, "{left_alone:?}");
    assert!(left_alone[0].contains("9100002"), "{left_alone:?}");
    assert!(
        left_alone[0].contains("stays 2 Delivered: the document says Shipped"),
        "{left_alone:?}"
    );
    assert!(left_alone[1].contains("9100003"), "{left_alone:?}");
    assert!(
        left_alone[1].contains("stays 1 Shipped: the document says Ordered"),
        "{left_alone:?}"
    );
    assert_eq!(
        kept(&owner).await,
        [("9000201".to_owned(), 1), ("9100002".to_owned(), 2)]
    );
    assert_eq!(documents_of(&owner, &first).await.len(), 1);
}

/// Sets a line's progress by hand.
async fn set_progress(person: &Visitor, purchase: &Value, line: usize, progress: Value) {
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        purchase["id"], purchase["lines"][line]["id"]
    );
    let response = person.put(&path).json(&progress).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn a_repeat_import_keeps_a_persons_corrections_to_progress_or_says_what_it_changed() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_in_progress.html";
    let first = import(&owner, membership, name, sample(name)).await;

    // Sam knows more than the page: the lamp has arrived, and so has one of
    // the two water bottles. Sam also sets the bath tissue back to Ordered.
    set_progress(&member, &first, 2, json!({ "delivered": 1 })).await;
    set_progress(&member, &first, 1, json!({ "shipped": 1, "delivered": 1 })).await;
    set_progress(&member, &first, 0, json!({ "ordered": 1 })).await;

    let again = upload(&owner, membership, name, sample(name)).await;

    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "updated");
    assert_eq!(
        progress_of(&again["purchase"]),
        [
            // The page says Delivered, which is further on than Ordered.
            all(&json!(1), "delivered"),
            // The page says Shipped and Ordered, which Sam's are ahead of.
            json!({ "ordered": 0, "shipped": 1, "delivered": 1, "cancelled": 0 }),
            all(&json!(1), "delivered"),
            all(&json!(1), "cancelled"),
        ]
    );
    // The correction that was overwritten is told.
    let changed = sentences(&again, "changed");
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(changed[0].contains("9000201"), "{changed:?}");
    assert!(
        changed[0].contains("was 1 Ordered and is now 1 Delivered"),
        "{changed:?}"
    );
    // So are the corrections that were kept against the page.
    let left_alone = sentences(&again, "left_alone");
    assert_eq!(left_alone.len(), 2, "{left_alone:?}");
    assert!(left_alone[0].contains("9100002"), "{left_alone:?}");
    assert!(
        left_alone[0].contains("stays 1 Shipped, 1 Delivered: the document says Shipped"),
        "{left_alone:?}"
    );
    assert!(left_alone[1].contains("9100003"), "{left_alone:?}");
    assert!(
        left_alone[1].contains("stays 1 Delivered: the document says Ordered"),
        "{left_alone:?}"
    );
    assert_eq!(
        kept(&member).await,
        [
            ("9000201".to_owned(), 1),
            ("9100002".to_owned(), 1),
            ("9100003".to_owned(), 1)
        ]
    );
}

#[tokio::test]
async fn importing_an_order_that_was_recorded_by_hand_updates_it_and_adds_no_second_one() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // Typed in when it was placed, with a total that is not the printed 55.56.
    let recorded = owner
        .post("/api/online-orders")
        .json(&json!({
            "order_number": "1000000001",
            "purchased_on": "2026-10-05",
            "membership_id": membership,
            "lines": [
                { "item_number": "9000201", "name": "Bath tissue", "quantity": 1, "price_cents": 2799 },
                { "item_number": "9000301", "name": "Peanut butter", "quantity": 2, "price_cents": 2498 },
            ],
            "shipping_cents": 0,
            "fees_cents": 0,
            "tax_cents": 0,
            "total_cents": 5297,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(recorded.status(), 201);
    let recorded: Value = recorded.json().await.unwrap();
    assert_eq!(kept(&owner).await, []);

    let name = "online_order_delivered.pdf";
    let again = upload(&owner, membership, name, sample(name)).await;

    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "updated");
    let updated = &again["purchase"];
    assert_eq!(updated["id"], recorded["id"]);
    assert_eq!(
        progress_of(updated),
        [all(&json!(1), "delivered"), all(&json!(2), "delivered")]
    );
    assert_eq!(sentences(&again, "changed").len(), 2);
    // What was typed stays, and the import says where the document differs.
    assert_eq!(updated["lines"][0]["product"]["name"], "Bath tissue");
    assert_eq!(updated["tax_cents"], 0);
    assert_eq!(updated["total_cents"], 5297);
    let left_alone = sentences(&again, "left_alone");
    assert_eq!(left_alone.len(), 1, "{left_alone:?}");
    assert!(left_alone[0].contains("$55.56"), "{left_alone:?}");
    assert!(left_alone[0].contains("$52.97"), "{left_alone:?}");
    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        kept(&owner).await,
        [("9000201".to_owned(), 1), ("9000301".to_owned(), 2)]
    );
}

#[tokio::test]
async fn an_order_that_does_not_add_up_needs_review_until_a_person_approves_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    // The sample adds up to 105.62. This page prints 2.00 more.
    let wrong = || {
        edited(
            "online_order_in_progress.html",
            &[("<div>$105.62</div>", "<div>$107.62</div>")],
        )
    };

    let purchase = import(&owner, membership, "order.html", wrong()).await;

    // What was read is recorded as printed, wrong as it is.
    assert_eq!(purchase["total_cents"], 10762);
    assert_eq!(purchase["needs_review"], true);
    let note = purchase["review_note"].as_str().unwrap();
    for amount in ["$105.62", "$107.62", "$2.00 more"] {
        assert!(note.contains(amount), "{note}");
    }
    let list = member.get_json("/api/needs-review").await;
    assert_eq!(list["purchases"].as_array().unwrap().len(), 1);
    assert_eq!(list["purchases"][0]["id"], purchase["id"]);
    assert_eq!(list["purchases"][0]["order_number"], "1000000003");
    assert_eq!(list["purchases"][0]["review_note"], purchase["review_note"]);
    // Its Delivered line does not count yet.
    assert_eq!(kept(&member).await, []);

    let path = format!("/api/purchases/{}/approve", purchase["id"]);
    let approved = member.post(&path).send().await.unwrap();
    assert_eq!(approved.status(), 200);
    assert_eq!(kept(&member).await, [("9000201".to_owned(), 1)]);

    // Importing it again does not undo the approval.
    let again = upload(&owner, membership, "order.html", wrong()).await;
    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "already_imported");
    assert_eq!(again["purchase"]["needs_review"], false);
    assert_eq!(
        member.get_json("/api/needs-review").await["purchases"],
        json!([])
    );
}

#[tokio::test]
async fn a_subtotal_that_the_lines_do_not_give_makes_an_order_need_review() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // The lines that are not Cancelled come to 102.96.
    let page = edited(
        "online_order_in_progress.html",
        &[("<div>$102.96</div>", "<div>$140.95</div>")],
    );

    let purchase = import(&owner, membership, "order.html", page).await;

    assert_eq!(purchase["needs_review"], true);
    let note = purchase["review_note"].as_str().unwrap();
    for amount in ["$102.96", "$140.95", "$37.99 more"] {
        assert!(note.contains(amount), "{note}");
    }
}

#[tokio::test]
async fn a_list_of_orders_cannot_be_imported_and_says_to_open_the_order() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_list.html";

    let response = upload(&owner, membership, name, sample(name)).await;

    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    let message = body["error"].as_str().unwrap();
    assert!(message.contains("View Order Details"), "{message}");
    assert!(message.contains("enter it by hand"), "{message}");
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
}

#[tokio::test]
async fn importing_an_order_needs_a_signed_in_person() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_delivered.html";

    let refused = upload(&installation.visitor(), membership, name, sample(name)).await;

    assert_eq!(refused.status(), 401);
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
}

#[tokio::test]
async fn an_imported_order_that_needs_review_can_be_corrected_and_then_approved() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // The sample adds up to 105.62. This page prints 2.00 more.
    let document = edited(
        "online_order_in_progress.html",
        &[("<div>$105.62</div>", "<div>$107.62</div>")],
    );
    let purchase = import(&owner, membership, "order.html", document).await;
    assert_eq!(purchase["needs_review"], true);
    let lines: Vec<Value> = purchase["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            json!({
                "id": line["id"],
                "item_number": line["product"]["item_number"],
                "quantity": line["quantity"],
                "price_cents": line["price_cents"],
            })
        })
        .collect();

    // The printed total was read wrongly: the person puts in the right one.
    let correction = json!({
        "order_number": purchase["order_number"],
        "purchased_on": purchase["purchased_on"],
        "membership_id": membership,
        "lines": lines,
        "order_discount_cents": purchase["order_discount_cents"],
        "shipping_cents": purchase["shipping_cents"],
        "fees_cents": purchase["fees_cents"],
        "tax_cents": purchase["tax_cents"],
        "total_cents": 10562,
    });
    let path = format!("/api/online-orders/{}", purchase["id"]);
    let response = owner.put(&path).json(&correction).send().await.unwrap();

    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    assert_eq!(corrected["total_cents"], 10562);
    assert_eq!(progress_of(&corrected), progress_of(&purchase));
    // Correcting alone does not approve it.
    assert_eq!(corrected["needs_review"], true);
    let approve = format!("/api/purchases/{}/approve", purchase["id"]);
    let approved = owner.post(&approve).send().await.unwrap();
    assert_eq!(approved.status(), 200);
    let approved: Value = approved.json().await.unwrap();
    assert_eq!(approved["needs_review"], false);
    assert_eq!(approved["total_cents"], 10562);
}

#[tokio::test]
async fn an_online_order_that_a_later_import_changed_was_read_from_the_newest_document() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let name = "online_order_in_progress.html";
    let first = import(&owner, membership, name, sample(name)).await;
    let documents = documents_of(&owner, &first).await;
    assert_eq!(first["read_from_document_id"], documents[0]["id"]);

    let again = upload(&owner, membership, "later.html", in_progress_later()).await;

    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "updated");
    let documents = documents_of(&owner, &first).await;
    assert_eq!(documents.len(), 2);
    assert_eq!(
        again["purchase"]["read_from_document_id"],
        documents[1]["id"]
    );
    // An import that changes nothing keeps no document, so it changes
    // nothing here either.
    let unchanged = upload(&owner, membership, "later.html", in_progress_later()).await;
    let unchanged: Value = unchanged.json().await.unwrap();
    assert_eq!(unchanged["outcome"], "already_imported");
    assert_eq!(
        unchanged["purchase"]["read_from_document_id"],
        documents[1]["id"]
    );
    // Only the newest is the one Corg keeps for the order.
    let remove = |document: &Value| owner.delete(&format!("/api/documents/{}", document["id"]));
    assert_eq!(remove(&documents[1]).send().await.unwrap().status(), 409);
    assert_eq!(remove(&documents[0]).send().await.unwrap().status(), 204);
}
