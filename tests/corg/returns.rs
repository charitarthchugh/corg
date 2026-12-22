use std::fs;

use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use crate::support::{Installation, NAME, Visitor};

/// Sends `body` to `path` and returns what Corg answered with `status`.
async fn post(person: &Visitor, path: &str, body: &Value, status: u16) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), status);
    response.json().await.unwrap()
}

/// A Warehouse Purchase of these `(item number, name, quantity)` lines.
fn warehouse_purchase(membership: i64, purchased_on: &str, lines: &[(&str, &str, i64)]) -> Value {
    json!({
        "purchased_on": purchased_on,
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": lines.iter().map(|(item_number, name, quantity)| json!({
            "item_number": item_number, "name": name, "quantity": quantity, "price_cents": 1000,
        })).collect::<Vec<_>>(),
        "tax_cents": 0,
        "total_cents": 1000 * lines.len(),
    })
}

/// A return of these `(item number, quantity)` lines, refunded at $5.00 each.
fn a_return(membership: i64, returned_on: &str, lines: &[(&str, i64)]) -> Value {
    json!({
        "returned_on": returned_on,
        "membership_id": membership,
        "lines": lines.iter().map(|(item_number, quantity)| json!({
            "item_number": item_number, "quantity": quantity, "refund_cents": 500 * quantity,
        })).collect::<Vec<_>>(),
        "refund_total_cents": lines.iter().map(|(_, quantity)| 500 * quantity).sum::<i64>(),
    })
}

#[tokio::test]
async fn a_return_is_recorded_with_its_date_membership_lines_and_refund_total() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;
    let membership = owner.add_membership("Executive").await;
    let purchase = post(
        &owner,
        "/api/purchases",
        &warehouse_purchase(membership, "2026-01-15", &[("1234567", "Olive Oil 2 L", 2)]),
        201,
    )
    .await;

    let recorded = post(
        &owner,
        "/api/returns",
        &json!({
            "returned_on": "2026-02-01",
            "membership_id": membership,
            "lines": [
                { "item_number": " 1234567 ", "quantity": 1, "refund_cents": 1699 },
                { "item_number": "7654321", "name": "Paper Towels", "quantity": 2, "refund_cents": 4598 },
            ],
            "refund_total_cents": 6927,
        }),
        201,
    )
    .await;

    assert_eq!(recorded["returned_on"], "2026-02-01");
    assert_eq!(
        recorded["membership"],
        json!({ "id": membership, "name": "Executive" })
    );
    assert_eq!(recorded["refund_total_cents"], 6927);
    assert_eq!(recorded["added_by"], NAME);
    let lines = recorded["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    // A return line for an item number that was bought is for the same product.
    assert_eq!(lines[0]["product"], purchase["lines"][0]["product"]);
    assert_eq!(lines[0]["quantity"], 1);
    assert_eq!(lines[0]["refund_cents"], 1699);
    assert_eq!(lines[1]["product"]["item_number"], "7654321");
    assert_eq!(lines[1]["product"]["name"], "Paper Towels");
    assert_eq!(lines[1]["quantity"], 2);
    assert_eq!(lines[1]["refund_cents"], 4598);
    // Nobody has confirmed where the goods came from.
    assert_eq!(lines[0]["purchase_line"], Value::Null);
    assert_eq!(lines[1]["purchase_line"], Value::Null);

    let member = installation.member("Sam").await;
    let path = format!("/api/returns/{}", recorded["id"]);
    assert_eq!(member.get_json(&path).await, recorded);
}

#[tokio::test]
async fn returns_are_listed_newest_first() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let mut ids = Vec::new();
    for returned_on in ["2026-02-01", "2026-03-01", "2026-01-20"] {
        let mut details = a_return(membership, returned_on, &[("1234567", 1)]);
        details["lines"][0]["name"] = json!("Olive Oil 2 L");
        ids.push(post(&owner, "/api/returns", &details, 201).await["id"].clone());
    }

    let returns = owner.get_json("/api/returns").await;

    assert_eq!(
        returns,
        json!([
            { "id": ids[1], "returned_on": "2026-03-01", "membership": { "id": membership, "name": "Gold Star" }, "refund_total_cents": 500, "needs_review": false, "review_note": null },
            { "id": ids[0], "returned_on": "2026-02-01", "membership": { "id": membership, "name": "Gold Star" }, "refund_total_cents": 500, "needs_review": false, "review_note": null },
            { "id": ids[2], "returned_on": "2026-01-20", "membership": { "id": membership, "name": "Gold Star" }, "refund_total_cents": 500, "needs_review": false, "review_note": null },
        ])
    );
}

#[tokio::test]
async fn a_return_that_cannot_be_one_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let mut good = a_return(membership, "2026-02-01", &[("1234567", 1)]);
    good["lines"][0]["name"] = json!("Olive Oil 2 L");
    let refusals: [(&str, Value, &str); 7] = [
        (
            "/returned_on",
            json!("yesterday"),
            "Enter the date of the return, like 2026-01-15.",
        ),
        (
            "/membership_id",
            json!(0),
            "Choose one of the household's memberships.",
        ),
        ("/lines", json!([]), "Enter at least one return line."),
        (
            "/lines/0/item_number",
            json!(" "),
            "Enter an item number for every return line.",
        ),
        (
            "/lines/0/quantity",
            json!(0),
            "Enter a quantity of at least 1 for item number 1234567.",
        ),
        (
            "/lines/0/refund_cents",
            json!(-1),
            "The refund for item number 1234567 cannot be less than zero.",
        ),
        (
            "/refund_total_cents",
            json!(-1),
            "The refund total cannot be less than zero.",
        ),
    ];

    for (field, value, message) in refusals {
        let mut details = good.clone();
        *details.pointer_mut(field).unwrap() = value;
        let refused = post(&owner, "/api/returns", &details, 422).await;
        assert_eq!(refused["error"], message);
    }
    // A product is named the first time its item number is recorded.
    let mut unnamed = good.clone();
    unnamed["lines"][0]["name"] = json!("");
    let refused = post(&owner, "/api/returns", &unnamed, 422).await;
    assert_eq!(refused["error"], "Enter a name for item number 1234567.");

    assert_eq!(owner.get_json("/api/returns").await, json!([]));
    let response = owner.get("/api/returns/1").send().await.unwrap();
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn nobody_records_or_sees_returns_without_signing_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let visitor = installation.visitor();

    let details = a_return(membership, "2026-02-01", &[("1234567", 1)]);
    let response = visitor
        .post("/api/returns")
        .json(&details)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    for path in [
        "/api/returns",
        "/api/returns/1",
        "/api/return-lines/unmatched",
    ] {
        assert_eq!(visitor.get(path).send().await.unwrap().status(), 401);
    }
}

/// Records a Warehouse Purchase and returns it as Corg answered.
async fn bought(person: &Visitor, membership: i64, on: &str, lines: &[(&str, &str, i64)]) -> Value {
    let purchase = warehouse_purchase(membership, on, lines);
    post(person, "/api/purchases", &purchase, 201).await
}

/// Records a return and returns it as Corg answered.
async fn returned(person: &Visitor, membership: i64, on: &str, lines: &[(&str, i64)]) -> Value {
    post(
        person,
        "/api/returns",
        &a_return(membership, on, lines),
        201,
    )
    .await
}

/// Asks to confirm that a line of a return came from a purchase line.
async fn confirm(
    person: &Visitor,
    a_return: &Value,
    line: usize,
    purchase_line: &Value,
) -> reqwest::Response {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][line]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase_line["id"] });
    person.put(&path).json(&chosen).send().await.unwrap()
}

/// Confirms a match and returns the return as Corg answered.
async fn confirmed(
    person: &Visitor,
    a_return: &Value,
    line: usize,
    purchase_line: &Value,
) -> Value {
    let response = confirm(person, a_return, line, purchase_line).await;
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

/// Why Corg refused to confirm a match.
async fn refused(person: &Visitor, a_return: &Value, line: usize, purchase_line: &Value) -> String {
    let response = confirm(person, a_return, line, purchase_line).await;
    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    body["error"].as_str().unwrap().to_owned()
}

/// Undoes the confirmed match of a line of a return.
async fn undo(person: &Visitor, a_return: &Value, line: usize) -> Value {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][line]["id"]
    );
    let response = person.delete(&path).send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

/// What is Kept, as `(product name, quantity Kept)`.
async fn kept(person: &Visitor) -> Vec<(String, i64)> {
    let kept = person.get_json("/api/kept").await;
    let kept = kept.as_array().unwrap().iter().map(|kept| {
        (
            kept["product"]["name"].as_str().unwrap().to_owned(),
            kept["kept_quantity"].as_i64().unwrap(),
        )
    });
    kept.collect()
}

fn names(kept: &[(&str, i64)]) -> Vec<(String, i64)> {
    kept.iter()
        .map(|(name, quantity)| ((*name).to_owned(), *quantity))
        .collect()
}

/// The ids of the Unmatched return lines, in the order Corg lists them.
async fn unmatched(person: &Visitor) -> Vec<Value> {
    let lines = person.get_json("/api/return-lines/unmatched").await;
    let lines = lines.as_array().unwrap().iter();
    lines.map(|line| line["id"].clone()).collect()
}

#[tokio::test]
async fn a_return_line_changes_nothing_until_a_person_confirms_its_purchase_line() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[
            ("1234567", "Olive Oil 2 L", 2),
            ("7654321", "Paper Towels", 1),
        ],
    )
    .await;

    let a_return = returned(&owner, membership, "2026-02-01", &[("7654321", 1)]).await;

    // Unmatched: the paper towels still count as Kept.
    assert_eq!(
        kept(&owner).await,
        names(&[("Olive Oil 2 L", 2), ("Paper Towels", 1)])
    );

    let member = installation.member("Sam").await;
    let matched = confirmed(&member, &a_return, 0, &purchase["lines"][1]).await;

    assert_eq!(
        matched["lines"][0]["purchase_line"],
        json!({
            "id": purchase["lines"][1]["id"],
            "purchase": { "id": purchase["id"], "purchased_on": "2026-01-15", "warehouse": "Seattle" },
            "quantity": 1,
            "confirmed_by": "Sam",
        })
    );
    let path = format!("/api/returns/{}", a_return["id"]);
    assert_eq!(owner.get_json(&path).await, matched);
    assert_eq!(kept(&owner).await, names(&[("Olive Oil 2 L", 2)]));
}

#[tokio::test]
async fn part_of_a_purchase_line_can_be_returned_and_the_rest_stays_kept() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 5)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 2)]).await;

    confirmed(&owner, &a_return, 0, &purchase["lines"][0]).await;

    let kept = owner.get_json("/api/kept").await;
    assert_eq!(kept[0]["kept_quantity"], 3);
    assert_eq!(
        kept[0]["purchase_lines"][0]["id"],
        purchase["lines"][0]["id"]
    );
    assert_eq!(kept[0]["purchase_lines"][0]["quantity"], 5);
    assert_eq!(kept[0]["purchase_lines"][0]["kept_quantity"], 3);
}

#[tokio::test]
async fn one_return_can_be_matched_to_lines_from_several_purchases() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let first = bought(
        &owner,
        membership,
        "2026-01-15",
        &[
            ("1234567", "Olive Oil 2 L", 2),
            ("7654321", "Paper Towels", 1),
        ],
    )
    .await;
    let second = bought(
        &owner,
        membership,
        "2026-01-22",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let order = post(
        &owner,
        "/api/online-orders",
        &json!({
            "order_number": "1122334455",
            "purchased_on": "2026-01-10",
            "membership_id": membership,
            "lines": [{ "item_number": "4000456", "name": "Bath Towels", "quantity": 3, "price_cents": 5997 }],
            "shipping_cents": 0,
            "fees_cents": 0,
            "tax_cents": 0,
            "total_cents": 5997,
        }),
        201,
    )
    .await;
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        order["id"], order["lines"][0]["id"]
    );
    let delivered = json!({ "delivered": 3 });
    let response = owner.put(&path).json(&delivered).send().await.unwrap();
    assert_eq!(response.status(), 200);

    // Two bottles of oil bought on different days go back with a pack of towels.
    let a_return = returned(
        &owner,
        membership,
        "2026-02-01",
        &[("1234567", 1), ("1234567", 1), ("4000456", 1)],
    )
    .await;
    confirmed(&owner, &a_return, 0, &first["lines"][0]).await;
    confirmed(&owner, &a_return, 1, &second["lines"][0]).await;
    let matched = confirmed(&owner, &a_return, 2, &order["lines"][0]).await;

    let purchases: Vec<&Value> = matched["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| &line["purchase_line"]["purchase"])
        .collect();
    assert_eq!(
        purchases,
        [
            &json!({ "id": first["id"], "purchased_on": "2026-01-15", "warehouse": "Seattle" }),
            &json!({ "id": second["id"], "purchased_on": "2026-01-22", "warehouse": "Seattle" }),
            &json!({ "id": order["id"], "purchased_on": "2026-01-10", "order_number": "1122334455" }),
        ]
    );
    assert_eq!(
        kept(&owner).await,
        names(&[
            ("Bath Towels", 2),
            ("Olive Oil 2 L", 1),
            ("Paper Towels", 1)
        ])
    );
}

#[tokio::test]
async fn a_confirmed_match_can_be_undone_and_kept_goes_back_up() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 2)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 2)]).await;
    confirmed(&owner, &a_return, 0, &purchase["lines"][0]).await;
    assert_eq!(kept(&owner).await, names(&[]));
    assert_eq!(unmatched(&owner).await, [] as [Value; 0]);

    let undone = undo(&owner, &a_return, 0).await;

    assert_eq!(undone, a_return);
    assert_eq!(kept(&owner).await, names(&[("Olive Oil 2 L", 2)]));
    assert_eq!(
        unmatched(&owner).await,
        [a_return["lines"][0]["id"].clone()]
    );
    // What was undone can be confirmed again.
    confirmed(&owner, &a_return, 0, &purchase["lines"][0]).await;
    assert_eq!(kept(&owner).await, names(&[]));
}

#[tokio::test]
async fn a_person_can_choose_a_different_purchase_line_for_a_matched_return_line() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let first = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let second = bought(
        &owner,
        membership,
        "2026-01-22",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    confirmed(&owner, &a_return, 0, &first["lines"][0]).await;

    let changed = confirmed(&owner, &a_return, 0, &second["lines"][0]).await;

    assert_eq!(
        changed["lines"][0]["purchase_line"]["id"],
        second["lines"][0]["id"]
    );
    let kept = owner.get_json("/api/kept").await;
    assert_eq!(kept[0]["kept_quantity"], 1);
    assert_eq!(kept[0]["purchase_lines"][0]["id"], first["lines"][0]["id"]);
    // Confirming the same purchase line again changes nothing.
    confirmed(&owner, &a_return, 0, &second["lines"][0]).await;
    assert_eq!(owner.get_json("/api/kept").await, kept);
}

#[tokio::test]
async fn a_list_shows_all_unmatched_return_lines() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[
            ("1234567", "Olive Oil 2 L", 2),
            ("7654321", "Paper Towels", 1),
        ],
    )
    .await;
    assert_eq!(
        owner.get_json("/api/return-lines/unmatched").await,
        json!([])
    );
    let older = returned(
        &owner,
        membership,
        "2026-02-01",
        &[("1234567", 1), ("7654321", 1)],
    )
    .await;
    let newer = returned(&owner, membership, "2026-02-10", &[("1234567", 1)]).await;

    let lines = owner.get_json("/api/return-lines/unmatched").await;
    let suggested = |line: usize| {
        json!({
            "id": purchase["lines"][line]["id"],
            "purchase": { "id": purchase["id"], "purchased_on": "2026-01-15", "warehouse": "Seattle" },
            "quantity": purchase["lines"][line]["quantity"],
            "kept_quantity": purchase["lines"][line]["quantity"],
        })
    };

    // Newest return first, and the lines of a return in its order.
    assert_eq!(
        lines,
        json!([
            {
                "id": newer["lines"][0]["id"],
                "return": {
                    "id": newer["id"],
                    "returned_on": "2026-02-10",
                    "membership": { "id": membership, "name": "Gold Star" },
                    "refund_total_cents": 500,
                    "needs_review": false,
                    "review_note": null,
                },
                "product": purchase["lines"][0]["product"],
                "quantity": 1,
                "refund_cents": 500,
                "suggested_match": suggested(0),
            },
            {
                "id": older["lines"][0]["id"],
                "return": {
                    "id": older["id"],
                    "returned_on": "2026-02-01",
                    "membership": { "id": membership, "name": "Gold Star" },
                    "refund_total_cents": 1000,
                    "needs_review": false,
                    "review_note": null,
                },
                "product": purchase["lines"][0]["product"],
                "quantity": 1,
                "refund_cents": 500,
                "suggested_match": suggested(0),
            },
            {
                "id": older["lines"][1]["id"],
                "return": {
                    "id": older["id"],
                    "returned_on": "2026-02-01",
                    "membership": { "id": membership, "name": "Gold Star" },
                    "refund_total_cents": 1000,
                    "needs_review": false,
                    "review_note": null,
                },
                "product": purchase["lines"][1]["product"],
                "quantity": 1,
                "refund_cents": 500,
                "suggested_match": suggested(1),
            },
        ])
    );

    confirmed(&owner, &older, 0, &purchase["lines"][0]).await;
    let member = installation.member("Sam").await;
    assert_eq!(
        unmatched(&member).await,
        [
            newer["lines"][0]["id"].clone(),
            older["lines"][1]["id"].clone()
        ]
    );
}

#[tokio::test]
async fn a_match_needs_a_return_line_and_a_purchase_line_that_exist() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 2)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    let other = returned(&owner, membership, "2026-02-02", &[("1234567", 1)]).await;

    let no_such_line = json!({ "id": 0 });
    let response = confirm(&owner, &a_return, 0, &no_such_line).await;
    assert_eq!(response.status(), 404);
    // A line of another return is not a line of this one.
    let mut mixed = a_return.clone();
    mixed["lines"][0]["id"] = other["lines"][0]["id"].clone();
    let response = confirm(&owner, &mixed, 0, &purchase["lines"][0]).await;
    assert_eq!(response.status(), 404);
    let response = confirm(&installation.visitor(), &a_return, 0, &purchase["lines"][0]).await;
    assert_eq!(response.status(), 401);

    assert_eq!(kept(&owner).await, names(&[("Olive Oil 2 L", 2)]));
    assert_eq!(unmatched(&owner).await.len(), 2);
}

#[tokio::test]
async fn matching_more_than_was_bought_and_not_already_returned_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 3)],
    )
    .await;
    let oil = &purchase["lines"][0];
    let too_many = returned(&owner, membership, "2026-02-01", &[("1234567", 4)]).await;
    let two = returned(
        &owner,
        membership,
        "2026-02-02",
        &[("1234567", 2), ("1234567", 2)],
    )
    .await;

    let message = refused(&owner, &too_many, 0, oil).await;
    assert_eq!(
        message,
        "The return line is for 4, but only 3 can still be returned on that purchase line: 3 bought and 0 already returned."
    );
    confirmed(&owner, &two, 0, oil).await;
    // Two of the three have gone back, so two more cannot.
    let message = refused(&owner, &two, 1, oil).await;
    assert_eq!(
        message,
        "The return line is for 2, but only 1 can still be returned on that purchase line: 3 bought and 2 already returned."
    );

    assert_eq!(kept(&owner).await, names(&[("Olive Oil 2 L", 1)]));
    assert_eq!(unmatched(&owner).await.len(), 2);
}

#[tokio::test]
async fn two_people_matching_at_once_cannot_return_more_than_was_bought() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 3)],
    )
    .await;
    let lines = [("1234567", 1); 8];
    let a_return = returned(&owner, membership, "2026-02-01", &lines).await;

    // Eight return lines of one bottle each ask for the three bottles at once.
    let mut attempts = tokio::task::JoinSet::new();
    for line in 0..lines.len() {
        let person = if line % 2 == 0 { &owner } else { &member };
        let path = format!(
            "/api/returns/{}/lines/{}/match",
            a_return["id"], a_return["lines"][line]["id"]
        );
        let chosen = json!({ "purchase_line_id": purchase["lines"][0]["id"] });
        attempts.spawn(person.put(&path).json(&chosen).send());
    }
    let mut statuses = Vec::new();
    while let Some(response) = attempts.join_next().await {
        statuses.push(response.unwrap().unwrap().status().as_u16());
    }

    statuses.sort_unstable();
    assert_eq!(statuses, [200, 200, 200, 422, 422, 422, 422, 422]);
    assert_eq!(kept(&owner).await, names(&[]));
    assert_eq!(unmatched(&owner).await.len(), 5);
}

#[tokio::test]
async fn a_service_cannot_be_matched() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("9000001", "Car Wash", 1)],
    )
    .await;
    let car_wash = &purchase["lines"][0];
    let path = format!("/api/products/{}", car_wash["product"]["id"]);
    let service = json!({ "is_service": true });
    let response = owner.patch(&path).json(&service).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let a_return = returned(&owner, membership, "2026-02-01", &[("9000001", 1)]).await;

    let message = refused(&owner, &a_return, 0, car_wash).await;

    assert_eq!(
        message,
        "Car Wash is a service, and a service cannot be returned."
    );
    assert_eq!(unmatched(&owner).await.len(), 1);
}

#[tokio::test]
async fn only_what_was_delivered_of_an_online_order_can_be_matched() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = post(
        &owner,
        "/api/online-orders",
        &json!({
            "order_number": "1122334455",
            "purchased_on": "2026-01-10",
            "membership_id": membership,
            "lines": [
                { "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999 },
                { "item_number": "4000456", "name": "Bath Towels", "quantity": 3, "price_cents": 5997 },
            ],
            "shipping_cents": 0,
            "fees_cents": 0,
            "tax_cents": 0,
            "total_cents": 35996,
        }),
        201,
    )
    .await;
    let (vacuum, towels) = (&order["lines"][0], &order["lines"][1]);
    let progress = async |line: &Value, progress: Value| {
        let path = format!(
            "/api/purchases/{}/lines/{}/progress",
            order["id"], line["id"]
        );
        let response = owner.put(&path).json(&progress).send().await.unwrap();
        assert_eq!(response.status(), 200);
    };
    let a_return = returned(
        &owner,
        membership,
        "2026-02-01",
        &[("4000123", 1), ("4000456", 2), ("4000456", 1)],
    )
    .await;

    let message = refused(&owner, &a_return, 0, vacuum).await;
    assert_eq!(
        message,
        "Nothing on that purchase line is Delivered yet, so nothing on it can be returned."
    );
    progress(vacuum, json!({ "cancelled": 1 })).await;
    let message = refused(&owner, &a_return, 0, vacuum).await;
    assert_eq!(
        message,
        "That purchase line was Cancelled, so nothing on it can be returned."
    );

    // One pack of towels arrived, one is on its way and one was Cancelled.
    progress(
        towels,
        json!({ "delivered": 1, "shipped": 1, "cancelled": 1 }),
    )
    .await;
    let message = refused(&owner, &a_return, 1, towels).await;
    assert_eq!(
        message,
        "The return line is for 2, but only 1 can still be returned on that purchase line: 1 Delivered and 0 already returned."
    );
    confirmed(&owner, &a_return, 2, towels).await;

    assert_eq!(kept(&owner).await, names(&[]));
    assert_eq!(unmatched(&owner).await.len(), 2);
}

#[tokio::test]
async fn correcting_a_purchase_cannot_make_kept_negative() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let lines = [
        ("1234567", "Olive Oil 2 L", 3),
        ("7654321", "Paper Towels", 1),
    ];
    let purchase = bought(&owner, membership, "2026-01-15", &lines).await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 2)]).await;
    confirmed(&owner, &a_return, 0, &purchase["lines"][0]).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    let correct = async |lines: &[(&str, &str, i64)], keep_oil: bool| {
        let mut correction = warehouse_purchase(membership, "2026-01-15", lines);
        if keep_oil {
            correction["lines"][0]["id"] = purchase["lines"][0]["id"].clone();
        }
        let response = owner.put(&path).json(&correction).send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap())
    };

    // Two bottles went back, so there cannot have been only one.
    let (status, body) = correct(&[("1234567", "Olive Oil 2 L", 1)], true).await;
    assert_eq!(status, 422);
    assert_eq!(
        body["error"],
        "2 of the purchase line for item number 1234567 are on confirmed return lines, so its quantity cannot be less than 2. Undo the matches first."
    );
    // Nor can the line be removed, or replaced by a new one.
    for lines in [
        &[("7654321", "Paper Towels", 1)],
        &[("1234567", "Olive Oil 2 L", 3)],
    ] {
        let (status, body) = correct(lines, false).await;
        assert_eq!(status, 422);
        assert_eq!(
            body["error"],
            "The purchase line for item number 1234567 has confirmed return lines, so it cannot be removed. Undo the matches first."
        );
    }
    // Nothing of a refused correction is kept.
    assert_eq!(owner.get_json(&path).await, purchase);
    assert_eq!(
        kept(&owner).await,
        names(&[("Olive Oil 2 L", 1), ("Paper Towels", 1)])
    );

    // Exactly what went back can stay as the quantity bought.
    let (status, _) = correct(&[("1234567", "Olive Oil 2 L", 2)], true).await;
    assert_eq!(status, 200);
    assert_eq!(kept(&owner).await, names(&[]));

    // Once the match is undone, the purchase can be corrected freely.
    undo(&owner, &a_return, 0).await;
    let (status, _) = correct(&[("7654321", "Paper Towels", 1)], false).await;
    assert_eq!(status, 200);
    assert_eq!(kept(&owner).await, names(&[("Paper Towels", 1)]));
}

#[tokio::test]
async fn correcting_progress_cannot_make_kept_negative() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = post(
        &owner,
        "/api/online-orders",
        &json!({
            "order_number": "1122334455",
            "purchased_on": "2026-01-10",
            "membership_id": membership,
            "lines": [{ "item_number": "4000456", "name": "Bath Towels", "quantity": 3, "price_cents": 5997 }],
            "shipping_cents": 0,
            "fees_cents": 0,
            "tax_cents": 0,
            "total_cents": 5997,
        }),
        201,
    )
    .await;
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        order["id"], order["lines"][0]["id"]
    );
    let progress = async |progress: Value| {
        let response = owner.put(&path).json(&progress).send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap())
    };
    assert_eq!(progress(json!({ "delivered": 3 })).await.0, 200);
    let a_return = returned(&owner, membership, "2026-02-01", &[("4000456", 2)]).await;
    confirmed(&owner, &a_return, 0, &order["lines"][0]).await;

    // Two packs went back, so two must have been Delivered.
    let (status, body) = progress(json!({ "delivered": 1, "cancelled": 2 })).await;
    assert_eq!(status, 422);
    assert_eq!(
        body["error"],
        "2 of this purchase line are on confirmed return lines, so at least 2 must be Delivered. Undo the matches first."
    );
    assert_eq!(kept(&owner).await, names(&[("Bath Towels", 1)]));

    assert_eq!(
        progress(json!({ "delivered": 2, "cancelled": 1 })).await.0,
        200
    );
    assert_eq!(kept(&owner).await, names(&[]));
    undo(&owner, &a_return, 0).await;
    assert_eq!(progress(json!({ "cancelled": 3 })).await.0, 200);
}

/// Sends a file to `path` the way a browser's file field does.
async fn attach(person: &Visitor, path: &str, name: &str, contents: Vec<u8>) -> reqwest::Response {
    let file = Part::bytes(contents).file_name(name.to_owned());
    let form = Form::new().part("file", file);
    person.post(path).multipart(form).send().await.unwrap()
}

#[tokio::test]
async fn a_return_can_have_documents_like_a_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 2)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    let of_return = format!("/api/returns/{}/documents", a_return["id"]);
    let of_purchase = format!("/api/purchases/{}/documents", purchase["id"]);
    assert_eq!(owner.get_json(&of_return).await, json!([]));
    let pdf = fs::read("tests/samples/costco/warehouse_return_receipt.pdf").unwrap();
    let photo = fs::read("tests/samples/costco/warehouse_receipt_photo.jpg").unwrap();

    let response = attach(&owner, &of_return, "return.pdf", pdf.clone()).await;
    assert_eq!(response.status(), 201);
    let receipt: Value = response.json().await.unwrap();
    let member = installation.member("Sam").await;
    let response = attach(&member, &of_return, "counter.jpg", photo.clone()).await;
    assert_eq!(response.status(), 201);
    let picture: Value = response.json().await.unwrap();
    let response = attach(&owner, &of_purchase, "receipt.pdf", pdf.clone()).await;
    assert_eq!(response.status(), 201);
    let of_the_purchase: Value = response.json().await.unwrap();

    assert_eq!(
        receipt,
        json!({
            "id": receipt["id"],
            "return_id": a_return["id"],
            "name": "return.pdf",
            "media_type": "application/pdf",
            "size_bytes": pdf.len(),
            "added_by": NAME,
        })
    );
    assert_eq!(picture["media_type"], "image/jpeg");
    assert_eq!(picture["added_by"], "Sam");
    // Each document belongs to the return or the purchase it was attached to.
    assert_eq!(owner.get_json(&of_return).await, json!([receipt, picture]));
    assert_eq!(owner.get_json(&of_purchase).await, json!([of_the_purchase]));
    assert_eq!(of_the_purchase["purchase_id"], purchase["id"]);
    assert_eq!(of_the_purchase.get("return_id"), None);

    let path = format!("/api/documents/{}/file", receipt["id"]);
    let viewed = member.get(&path).send().await.unwrap();
    assert_eq!(viewed.status(), 200);
    assert_eq!(viewed.headers()["content-type"], "application/pdf");
    assert_eq!(viewed.bytes().await.unwrap(), pdf);
    let path = format!("/api/documents/{}/download", picture["id"]);
    let downloaded = owner.get(&path).send().await.unwrap();
    assert_eq!(
        downloaded.headers()["content-disposition"],
        "attachment; filename=\"counter.jpg\""
    );
    assert_eq!(downloaded.bytes().await.unwrap(), photo);

    let path = format!("/api/documents/{}", receipt["id"]);
    assert_eq!(owner.delete(&path).send().await.unwrap().status(), 204);
    assert_eq!(owner.get_json(&of_return).await, json!([picture]));
    let stored = fs::read_dir(installation.data.path().join("documents")).unwrap();
    assert_eq!(stored.count(), 2);
}

#[tokio::test]
async fn a_document_for_a_return_is_refused_like_one_for_a_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let mut details = a_return(membership, "2026-02-01", &[("1234567", 1)]);
    details["lines"][0]["name"] = json!("Olive Oil 2 L");
    let a_return = post(&owner, "/api/returns", &details, 201).await;
    let of_return = format!("/api/returns/{}/documents", a_return["id"]);
    let pdf = fs::read("tests/samples/costco/warehouse_return_receipt.pdf").unwrap();

    let response = attach(&owner, &of_return, "notes.txt", b"1 x olive oil".to_vec()).await;
    assert_eq!(response.status(), 415);
    let response = attach(&owner, "/api/returns/0/documents", "r.pdf", pdf.clone()).await;
    assert_eq!(response.status(), 404);
    let response = owner.get("/api/returns/0/documents").send().await.unwrap();
    assert_eq!(response.status(), 404);
    let visitor = installation.visitor();
    let response = attach(&visitor, &of_return, "r.pdf", pdf).await;
    assert_eq!(response.status(), 401);
    assert_eq!(visitor.get(&of_return).send().await.unwrap().status(), 401);

    assert_eq!(owner.get_json(&of_return).await, json!([]));
    assert!(!installation.data.path().join("documents").exists());
}

#[tokio::test]
async fn a_purchase_that_needs_review_cannot_be_matched_until_it_is_approved() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // Its lines do not add up to its printed total, so it Needs Review.
    let receipt = fs::read("tests/samples/costco/warehouse_receipt_wrong_total.pdf").unwrap();
    let form = Form::new()
        .text("membership_id", membership.to_string())
        .part("file", Part::bytes(receipt).file_name("receipt.pdf"));
    let response = owner
        .post("/api/imports")
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let imported: Value = response.json().await.unwrap();
    let purchase = &imported["purchase"];
    assert_eq!(purchase["needs_review"], true);
    let a_return = returned(&owner, membership, "2026-12-01", &[("9000101", 1)]).await;

    let message = refused(&owner, &a_return, 0, &purchase["lines"][0]).await;
    assert_eq!(
        message,
        "That purchase Needs Review, so nothing on it counts yet. Approve it before matching a return line to it."
    );
    assert_eq!(unmatched(&owner).await.len(), 1);

    let path = format!("/api/purchases/{}/approve", purchase["id"]);
    assert_eq!(owner.post(&path).send().await.unwrap().status(), 200);
    confirmed(&owner, &a_return, 0, &purchase["lines"][0]).await;
    let eggs = kept(&owner).await;
    assert!(eggs.iter().all(|(_, quantity)| *quantity == 1), "{eggs:?}");
    assert_eq!(eggs.len(), 2);
}

#[tokio::test]
async fn a_return_line_is_matched_only_to_a_purchase_line_of_the_same_product() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let lines = [
        ("1234567", "Olive Oil 2 L", 2),
        ("7654321", "Paper Towels", 2),
    ];
    let purchase = bought(&owner, membership, "2026-01-15", &lines).await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;

    let message = refused(&owner, &a_return, 0, &purchase["lines"][1]).await;

    assert_eq!(
        message,
        "That purchase line is for Paper Towels, item number 7654321, but the return line is for Olive Oil 2 L, item number 1234567. A return line is matched to a purchase line of the same product."
    );
    assert_eq!(
        kept(&owner).await,
        names(&[("Olive Oil 2 L", 2), ("Paper Towels", 2)])
    );
    assert_eq!(unmatched(&owner).await.len(), 1);
}

#[tokio::test]
async fn the_item_number_of_a_purchase_line_with_confirmed_return_lines_cannot_be_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let lines = [("1234567", "Olive Oil 2 L", 2)];
    let purchase = bought(&owner, membership, "2026-01-15", &lines).await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    confirmed(&owner, &a_return, 0, &purchase["lines"][0]).await;
    let path = format!("/api/purchases/{}", purchase["id"]);
    let mut correction =
        warehouse_purchase(membership, "2026-01-15", &[("7654321", "Paper Towels", 2)]);
    correction["lines"][0]["id"] = purchase["lines"][0]["id"].clone();

    let response = owner.put(&path).json(&correction).send().await.unwrap();

    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["error"],
        "The purchase line for item number 1234567 has confirmed return lines, so its item number cannot be corrected. Undo the matches first."
    );
    assert_eq!(owner.get_json(&path).await, purchase);

    // Once the match is undone, the line can become another product.
    undo(&owner, &a_return, 0).await;
    let response = owner.put(&path).json(&correction).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

/// Asks to correct a return and returns the status and what Corg answered.
async fn correct(person: &Visitor, a_return: &Value, correction: &Value) -> (u16, Value) {
    let path = format!("/api/returns/{}", a_return["id"]);
    let response = person.put(&path).json(correction).send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn a_return_and_its_lines_can_be_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let gold_star = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    bought(
        &owner,
        gold_star,
        "2026-01-15",
        &[
            ("1234567", "Olive Oil 2 L", 2),
            ("7654321", "Paper Towels", 1),
            ("5550001", "Batteries", 1),
        ],
    )
    .await;
    let lines = [("1234567", 1), ("7654321", 1)];
    let recorded = returned(&owner, gold_star, "2026-02-01", &lines).await;

    // Anyone in the household corrects it: the date, the membership, a
    // line, a line that should not be there and one that was left out.
    let member = installation.member("Sam").await;
    let correction = json!({
        "returned_on": "2026-02-03",
        "membership_id": executive,
        "lines": [
            { "id": recorded["lines"][0]["id"], "item_number": "1234567", "quantity": 2, "refund_cents": 3398 },
            { "item_number": "5550001", "quantity": 1, "refund_cents": 1499 },
        ],
        "refund_total_cents": 4897,
    });
    let (status, corrected) = correct(&member, &recorded, &correction).await;

    assert_eq!(status, 200);
    assert_eq!(corrected["id"], recorded["id"]);
    assert_eq!(corrected["returned_on"], "2026-02-03");
    assert_eq!(corrected["membership"]["name"], "Executive");
    assert_eq!(corrected["refund_total_cents"], 4897);
    assert_eq!(corrected["added_by"], NAME);
    let lines = corrected["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], recorded["lines"][0]["id"]);
    assert_eq!(lines[0]["quantity"], 2);
    assert_eq!(lines[0]["refund_cents"], 3398);
    assert_eq!(lines[1]["product"]["name"], "Batteries");
    assert_eq!(lines[1]["refund_cents"], 1499);
    let path = format!("/api/returns/{}", recorded["id"]);
    assert_eq!(owner.get_json(&path).await, corrected);
}

#[tokio::test]
async fn a_correction_that_cannot_be_a_return_is_refused_and_changes_nothing() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    bought(
        &owner,
        membership,
        "2026-01-15",
        &[("1234567", "Olive Oil 2 L", 2)],
    )
    .await;
    let recorded = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    let other = returned(&owner, membership, "2026-02-02", &[("1234567", 1)]).await;
    let path = format!("/api/returns/{}", recorded["id"]);

    let mut no_lines = a_return(membership, "2026-02-01", &[]);
    no_lines["lines"] = json!([]);
    let (status, body) = correct(&owner, &recorded, &no_lines).await;
    assert_eq!(status, 422);
    assert_eq!(body["error"], "Enter at least one return line.");

    // A line of another return cannot be taken into this one.
    let mut taken = a_return(membership, "2026-02-01", &[("1234567", 1)]);
    taken["lines"][0]["id"] = other["lines"][0]["id"].clone();
    let (status, body) = correct(&owner, &recorded, &taken).await;
    assert_eq!(status, 422);
    assert_eq!(
        body["error"],
        "A return line does not belong to this return."
    );

    // Nor can a new return be recorded with a line that exists.
    let response = owner
        .post("/api/returns")
        .json(&taken)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 422);

    assert_eq!(owner.get_json(&path).await["lines"], recorded["lines"]);
    let missing = json!({ "id": 0 });
    let good = a_return(membership, "2026-02-01", &[("1234567", 1)]);
    assert_eq!(correct(&owner, &missing, &good).await.0, 404);
    let visitor = installation.visitor();
    let response = visitor.put(&path).json(&good).send().await.unwrap();
    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn a_corrected_return_keeps_only_confirmed_matches_that_the_match_rules_allow() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let lines = [
        ("1234567", "Olive Oil 2 L", 2),
        ("7654321", "Paper Towels", 5),
    ];
    let purchase = bought(&owner, membership, "2026-01-15", &lines).await;
    let recorded = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    confirmed(&owner, &recorded, 0, &purchase["lines"][0]).await;
    let correction = |item_number: &str, quantity: i64| {
        let mut correction = a_return(membership, "2026-02-01", &[(item_number, quantity)]);
        correction["lines"][0]["id"] = recorded["lines"][0]["id"].clone();
        correction
    };

    // Three bottles cannot have come from a purchase line of two.
    let (status, body) = correct(&owner, &recorded, &correction("1234567", 3)).await;
    assert_eq!(status, 422);
    assert_eq!(
        body["error"],
        "The return line for item number 1234567 has a confirmed match that this correction would break. The return line is for 3, but only 2 can still be returned on that purchase line: 2 bought and 0 already returned. Undo the match first."
    );
    // Nor can the olive oil it was matched to have been paper towels.
    let (status, body) = correct(&owner, &recorded, &correction("7654321", 1)).await;
    assert_eq!(status, 422);
    assert_eq!(
        body["error"],
        "The return line for item number 7654321 has a confirmed match that this correction would break. That purchase line is for Olive Oil 2 L, item number 1234567, but the return line is for Paper Towels, item number 7654321. A return line is matched to a purchase line of the same product. Undo the match first."
    );
    assert_eq!(
        kept(&owner).await,
        names(&[("Olive Oil 2 L", 1), ("Paper Towels", 5)])
    );

    // A correction the rules allow keeps the match, and Kept follows it.
    let (status, corrected) = correct(&owner, &recorded, &correction("1234567", 2)).await;
    assert_eq!(status, 200);
    assert_eq!(
        corrected["lines"][0]["purchase_line"]["id"],
        purchase["lines"][0]["id"]
    );
    assert_eq!(kept(&owner).await, names(&[("Paper Towels", 5)]));

    // Leaving a matched line out removes its match with it.
    let replaced = a_return(membership, "2026-02-01", &[("7654321", 1)]);
    let (status, corrected) = correct(&owner, &recorded, &replaced).await;
    assert_eq!(status, 200);
    assert_eq!(corrected["lines"][0]["purchase_line"], Value::Null);
    assert_eq!(
        kept(&owner).await,
        names(&[("Olive Oil 2 L", 2), ("Paper Towels", 5)])
    );
}
