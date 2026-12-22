//! Suggested Matches: the purchase line Corg proposes for an Unmatched
//! return line. Only a person's confirmation changes what is Kept.

use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

/// Sends `body` to `path` and returns what Corg answered with 201.
async fn post(person: &Visitor, path: &str, body: &Value) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// Records a Warehouse Purchase of these `(item number, name, quantity)`
/// lines and returns it as Corg answered.
async fn bought(person: &Visitor, membership: i64, on: &str, lines: &[(&str, &str, i64)]) -> Value {
    let purchase = json!({
        "purchased_on": on,
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": lines.iter().map(|(item_number, name, quantity)| json!({
            "item_number": item_number, "name": name, "quantity": quantity, "price_cents": 1000,
        })).collect::<Vec<_>>(),
        "tax_cents": 0,
        "total_cents": 1000 * lines.len(),
    });
    post(person, "/api/purchases", &purchase).await
}

/// Records a return of these `(item number, quantity)` lines and returns it
/// as Corg answered.
async fn returned(person: &Visitor, membership: i64, on: &str, lines: &[(&str, i64)]) -> Value {
    let details = json!({
        "returned_on": on,
        "membership_id": membership,
        "lines": lines.iter().map(|(item_number, quantity)| json!({
            "item_number": item_number, "name": "Something", "quantity": quantity, "refund_cents": 500 * quantity,
        })).collect::<Vec<_>>(),
        "refund_total_cents": lines.iter().map(|(_, quantity)| 500 * quantity).sum::<i64>(),
    });
    post(person, "/api/returns", &details).await
}

/// The return as Corg shows it now.
async fn shown(person: &Visitor, a_return: &Value) -> Value {
    person
        .get_json(&format!("/api/returns/{}", a_return["id"]))
        .await
}

/// Confirms that a line of a return came from the purchase line with this
/// id, and returns the return as Corg answered.
async fn confirmed(
    person: &Visitor,
    a_return: &Value,
    line: usize,
    purchase_line: &Value,
) -> Value {
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][line]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase_line });
    let response = person.put(&path).json(&chosen).send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

/// How many of the product with this name are Kept.
async fn kept(person: &Visitor, name: &str) -> i64 {
    let kept = person.get_json("/api/kept").await;
    let kept = kept.as_array().unwrap().iter();
    kept.filter(|kept| kept["product"]["name"] == name)
        .map(|kept| kept["kept_quantity"].as_i64().unwrap())
        .sum()
}

#[tokio::test]
async fn an_unmatched_return_line_shows_a_suggested_match_for_the_same_product() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-15",
        &[
            ("7654321", "Paper Towels", 1),
            ("1234567", "Olive Oil 2 L", 2),
        ],
    )
    .await;

    let recorded = returned(
        &owner,
        membership,
        "2026-02-01",
        &[("1234567", 1), ("1111111", 1)],
    )
    .await;

    assert_eq!(
        recorded["lines"][0]["suggested_match"],
        json!({
            "id": purchase["lines"][1]["id"],
            "purchase": { "id": purchase["id"], "purchased_on": "2026-01-15", "warehouse": "Seattle" },
            "quantity": 2,
            "kept_quantity": 2,
        })
    );
    // Nothing with item number 1111111 was ever bought.
    assert_eq!(recorded["lines"][1]["suggested_match"], Value::Null);
    let member = installation.member("Sam").await;
    assert_eq!(shown(&member, &recorded).await, recorded);
    let unmatched = member.get_json("/api/return-lines/unmatched").await;
    assert_eq!(
        unmatched[0]["suggested_match"],
        recorded["lines"][0]["suggested_match"]
    );
    assert_eq!(unmatched[1]["suggested_match"], Value::Null);
}

#[tokio::test]
async fn purchase_lines_with_nothing_left_to_return_are_not_suggested() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let older = bought(
        &owner,
        membership,
        "2026-01-10",
        &[("1234567", "Olive Oil 2 L", 2)],
    )
    .await;
    let newer = bought(
        &owner,
        membership,
        "2026-01-20",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let order = json!({
        "order_number": "1122334455",
        "purchased_on": "2026-01-25",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "quantity": 1, "price_cents": 1000 }],
        "shipping_cents": 0,
        "fees_cents": 0,
        "tax_cents": 0,
        "total_cents": 1000,
    });
    let order = post(&owner, "/api/online-orders", &order).await;
    let (older_line, newer_line) = (&older["lines"][0]["id"], &newer["lines"][0]["id"]);
    let first = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    // The bottle ordered online is not Delivered, so it cannot have gone back.
    assert_eq!(first["lines"][0]["suggested_match"]["id"], *newer_line);

    // The newer purchase line's only bottle goes back.
    confirmed(&owner, &first, 0, newer_line).await;

    let second = returned(&owner, membership, "2026-02-02", &[("1234567", 1)]).await;
    assert_eq!(second["lines"][0]["suggested_match"]["id"], *older_line);
    assert_eq!(second["lines"][0]["suggested_match"]["kept_quantity"], 2);
    // Three bottles cannot have come from a purchase line with two left.
    let third = returned(&owner, membership, "2026-02-03", &[("1234567", 3)]).await;
    assert_eq!(third["lines"][0]["suggested_match"], Value::Null);

    // Once Delivered, the bottle ordered online is the newest candidate.
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        order["id"], order["lines"][0]["id"]
    );
    let delivered = owner
        .put(&path)
        .json(&json!({ "delivered": 1 }))
        .send()
        .await
        .unwrap();
    assert_eq!(delivered.status(), 200);
    let second = shown(&owner, &second).await;
    assert_eq!(
        second["lines"][0]["suggested_match"]["id"],
        order["lines"][0]["id"]
    );
    assert_eq!(
        second["lines"][0]["suggested_match"]["purchase"],
        json!({ "id": order["id"], "purchased_on": "2026-01-25", "order_number": "1122334455" })
    );
}

#[tokio::test]
async fn a_service_is_never_suggested() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = bought(
        &owner,
        membership,
        "2026-01-10",
        &[("9000001", "Car Wash", 1)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("9000001", 1)]).await;
    assert_eq!(
        a_return["lines"][0]["suggested_match"]["id"],
        purchase["lines"][0]["id"]
    );

    let path = format!("/api/products/{}", purchase["lines"][0]["product"]["id"]);
    let changed = owner
        .patch(&path)
        .json(&json!({ "is_service": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 200);

    let a_return = shown(&owner, &a_return).await;
    assert_eq!(a_return["lines"][0]["suggested_match"], Value::Null);
}

#[tokio::test]
async fn purchases_made_after_the_return_are_not_suggested() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let before = bought(
        &owner,
        membership,
        "2026-01-10",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    bought(
        &owner,
        membership,
        "2026-02-02",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let same_day = bought(
        &owner,
        membership,
        "2026-03-01",
        &[("7654321", "Paper Towels", 1)],
    )
    .await;
    bought(
        &owner,
        membership,
        "2026-03-02",
        &[("1111111", "Batteries", 1)],
    )
    .await;

    let a_return = returned(
        &owner,
        membership,
        "2026-02-01",
        &[("1234567", 1), ("1111111", 1)],
    )
    .await;
    let later = returned(&owner, membership, "2026-03-01", &[("7654321", 1)]).await;

    assert_eq!(
        a_return["lines"][0]["suggested_match"]["id"],
        before["lines"][0]["id"]
    );
    // The batteries were only bought after this return.
    assert_eq!(a_return["lines"][1]["suggested_match"], Value::Null);
    // Goods can go back on the day they were bought.
    assert_eq!(
        later["lines"][0]["suggested_match"]["id"],
        same_day["lines"][0]["id"]
    );
}

#[tokio::test]
async fn of_several_candidates_the_newest_purchase_is_suggested_every_time() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let oil = ("1234567", "Olive Oil 2 L", 1);
    // Recorded out of order: the date of the purchase decides, not when it
    // was entered.
    let newest = bought(
        &owner,
        membership,
        "2026-01-20",
        &[("7654321", "Paper Towels", 1), oil, oil],
    )
    .await;
    bought(&owner, membership, "2026-01-05", &[oil]).await;
    bought(&owner, membership, "2026-01-12", &[oil]).await;

    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;

    // On one purchase, the line that comes first.
    let suggested = a_return["lines"][0]["suggested_match"]["id"].clone();
    assert_eq!(suggested, newest["lines"][1]["id"]);
    for _ in 0..3 {
        let again = shown(&owner, &a_return).await;
        assert_eq!(again["lines"][0]["suggested_match"]["id"], suggested);
        let unmatched = owner.get_json("/api/return-lines/unmatched").await;
        assert_eq!(unmatched[0]["suggested_match"]["id"], suggested);
    }

    // Of two purchases on the same day, the one recorded later.
    let same_day = bought(&owner, membership, "2026-01-20", &[oil]).await;
    let again = shown(&owner, &a_return).await;
    assert_eq!(
        again["lines"][0]["suggested_match"]["id"],
        same_day["lines"][0]["id"]
    );
}

#[tokio::test]
async fn a_suggestion_changes_nothing_until_a_person_confirms_it() {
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

    let suggested = a_return["lines"][0]["suggested_match"]["id"].clone();
    assert_eq!(suggested, purchase["lines"][0]["id"]);
    // The return line is still Unmatched, and both bottles are still Kept.
    let member = installation.member("Sam").await;
    assert_eq!(
        shown(&member, &a_return).await["lines"][0]["purchase_line"],
        Value::Null
    );
    let unmatched = member.get_json("/api/return-lines/unmatched").await;
    assert_eq!(unmatched[0]["id"], a_return["lines"][0]["id"]);
    assert_eq!(kept(&member, "Olive Oil 2 L").await, 2);

    let matched = confirmed(&member, &a_return, 0, &suggested).await;

    assert_eq!(matched["lines"][0]["purchase_line"]["id"], suggested);
    assert_eq!(matched["lines"][0]["purchase_line"]["confirmed_by"], "Sam");
    // A matched return line has nothing left to suggest.
    assert_eq!(matched["lines"][0]["suggested_match"], Value::Null);
    assert_eq!(
        member.get_json("/api/return-lines/unmatched").await,
        json!([])
    );
    assert_eq!(kept(&member, "Olive Oil 2 L").await, 1);
}

#[tokio::test]
async fn a_person_can_choose_a_different_purchase_line_than_the_one_suggested() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let older = bought(
        &owner,
        membership,
        "2026-01-10",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let newer = bought(
        &owner,
        membership,
        "2026-01-20",
        &[("1234567", "Olive Oil 2 L", 1)],
    )
    .await;
    let a_return = returned(&owner, membership, "2026-02-01", &[("1234567", 1)]).await;
    assert_eq!(
        a_return["lines"][0]["suggested_match"]["id"],
        newer["lines"][0]["id"]
    );

    let matched = confirmed(&owner, &a_return, 0, &older["lines"][0]["id"]).await;

    assert_eq!(
        matched["lines"][0]["purchase_line"]["id"],
        older["lines"][0]["id"]
    );
    // The suggested purchase line is untouched: its bottle is still Kept.
    let kept = owner.get_json("/api/kept").await;
    assert_eq!(kept[0]["kept_quantity"], 1);
    assert_eq!(kept[0]["purchase_lines"][0]["id"], newer["lines"][0]["id"]);
}
