//! The dashboard: what needs attention, what was spent and what is Kept.

use serde_json::{Value, json};

use crate::support::{
    Installation, Visitor, return_receipt_with_wrong_total, sample, upload, warehouse_purchase,
};

/// Sends `body` to `path` and returns what Corg answered when it recorded it.
async fn post(person: &Visitor, path: &str, body: &Value) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), 201, "{path}");
    response.json().await.unwrap()
}

/// Imports a sample document and returns what Corg answered.
async fn import(person: &Visitor, membership: i64, name: &str) -> Value {
    let response = upload(person, membership, name, sample(name)).await;
    assert_eq!(response.status(), 201, "{name}");
    response.json().await.unwrap()
}

/// An Online Order of a robot vacuum and three packs of bath towels, with
/// 10.00 off the order as a whole.
fn vacuum_and_towels(membership: i64, purchased_on: &str) -> Value {
    json!({
        "order_number": "1122334455",
        "purchased_on": purchased_on,
        "membership_id": membership,
        "lines": [
            { "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999, "discount_cents": 5000 },
            { "item_number": "4000456", "name": "Bath Towels 6-pack", "quantity": 3, "price_cents": 6000 },
        ],
        "order_discount_cents": 1000,
        "shipping_cents": 599,
        "fees_cents": 250,
        "tax_cents": 3000,
        "total_cents": 33848,
    })
}

/// Changes the progress of a purchase line.
async fn progress(person: &Visitor, purchase: &Value, line: usize, progress: Value) {
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        purchase["id"], purchase["lines"][line]["id"]
    );
    let response = person.put(&path).json(&progress).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn a_new_installation_has_an_empty_dashboard() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;

    let dashboard = member.get_json("/api/dashboard").await;

    assert_eq!(
        dashboard,
        json!({
            "household_name": "",
            "memberships": 0,
            "purchases": 0,
            "returns": 0,
            "can_read_photos": false,
            "needs_review": { "purchases": 0, "returns": 0 },
            "unmatched_return_lines": 0,
            "online_order_lines": { "ordered": 0, "shipped": 0 },
            "price_paid": { "this_month_cents": 0, "this_year_cents": 0 },
            "refunds": { "this_month_cents": 0, "this_year_cents": 0 },
            "price_adjustments": { "this_month_cents": 0, "this_year_cents": 0 },
            "kept": { "products": 0, "quantity": 0 },
            "recent_purchases": [],
            "recent_returns": [],
        })
    );
}

#[tokio::test]
async fn nobody_sees_the_dashboard_without_signing_in() {
    let installation = Installation::with_owner().await;

    let response = installation.visitor().get("/api/dashboard").send().await;

    assert_eq!(response.unwrap().status(), 401);
}

#[tokio::test]
async fn the_dashboard_counts_what_waits_for_a_person() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    import(&owner, membership, "warehouse_receipt_wrong_total.html").await;
    post(
        &owner,
        "/api/purchases",
        &warehouse_purchase(membership, "2026-01-15", &[("1234567", "Olive Oil 2 L", 2)]),
    )
    .await;
    // Two Unmatched return lines, and one more on a return in Trash.
    let a_return = json!({
        "returned_on": "2026-01-20",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "quantity": 1, "refund_cents": 500 },
            { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "refund_cents": 500 },
        ],
        "refund_total_cents": 1000,
    });
    post(&owner, "/api/returns", &a_return).await;
    let deleted = post(&owner, "/api/returns", &a_return).await;
    let deleted = format!("/api/returns/{}", deleted["id"]);
    assert_eq!(owner.delete(&deleted).send().await.unwrap().status(), 200);
    // The vacuum is Shipped. One pack of towels is Ordered, one Shipped, one Delivered.
    let order = post(
        &owner,
        "/api/online-orders",
        &vacuum_and_towels(membership, "2026-01-10"),
    )
    .await;
    progress(&owner, &order, 0, json!({ "shipped": 1 })).await;
    let split = json!({ "ordered": 1, "shipped": 1, "delivered": 1 });
    progress(&owner, &order, 1, split).await;

    let dashboard = owner.get_json("/api/dashboard").await;

    assert_eq!(dashboard["memberships"], 1);
    assert_eq!(dashboard["purchases"], 3);
    assert_eq!(dashboard["returns"], 1);
    assert_eq!(
        dashboard["needs_review"],
        json!({ "purchases": 1, "returns": 0 })
    );
    assert_eq!(dashboard["unmatched_return_lines"], 2);
    assert_eq!(
        dashboard["online_order_lines"],
        json!({ "ordered": 1, "shipped": 2 })
    );
}

/// A Warehouse Purchase of olive oil and paper towels with a Price Paid of
/// 27.98 and 19.99.
fn oil_and_towels(membership: i64, purchased_on: &str) -> Value {
    json!({
        "purchased_on": purchased_on,
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 3398, "discount_cents": 600 },
            { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "price_cents": 1999 },
        ],
        "tax_cents": 205,
        "total_cents": 5002,
    })
}

/// A return of one bottle of olive oil for this refund.
fn oil_returned(membership: i64, returned_on: &str, refund_cents: i64) -> Value {
    json!({
        "returned_on": returned_on,
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "refund_cents": refund_cents }],
        "refund_total_cents": refund_cents,
    })
}

async fn delete(person: &Visitor, path: &str) {
    assert_eq!(person.delete(path).send().await.unwrap().status(), 200);
}

/// The test clock starts on 1 January 2026.
#[tokio::test]
async fn the_dashboard_adds_up_this_month_and_this_year_without_needs_review_or_trash() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // This month: a Price Paid of 47.97, with Price Adjustments this month and next.
    let kept = post(
        &owner,
        "/api/purchases",
        &oil_and_towels(membership, "2026-01-15"),
    )
    .await;
    let adjustments = format!(
        "/api/purchases/{}/lines/{}/price-adjustments",
        kept["id"], kept["lines"][0]["id"]
    );
    let adjustment = json!({ "adjusted_on": "2026-01-25", "amount_cents": 400 });
    post(&owner, &adjustments, &adjustment).await;
    let adjustment = json!({ "adjusted_on": "2026-02-10", "amount_cents": 300 });
    post(&owner, &adjustments, &adjustment).await;
    // This month: 249.99 and 40.00 of the 60.00 of towels that is not
    // Cancelled, less 10.00 off the order, so a Price Paid of 279.99.
    let order = post(
        &owner,
        "/api/online-orders",
        &vacuum_and_towels(membership, "2026-01-10"),
    )
    .await;
    progress(&owner, &order, 1, json!({ "ordered": 2, "cancelled": 1 })).await;
    // Later this year, and last year.
    let later = warehouse_purchase(
        membership,
        "2026-02-03",
        &[("11", "Eggs", 1), ("12", "Milk", 1)],
    );
    post(&owner, "/api/purchases", &later).await;
    let last_year = warehouse_purchase(membership, "2025-12-20", &[("11", "Eggs", 1)]);
    post(&owner, "/api/purchases", &last_year).await;
    // What Needs Review or is in Trash does not count.
    let wrong = import(&owner, membership, "warehouse_receipt_wrong_total.html").await;
    assert_eq!(wrong["purchase"]["needs_review"], true);
    assert_eq!(wrong["purchase"]["purchased_on"], "2026-11-21");
    let deleted = post(
        &owner,
        "/api/purchases",
        &oil_and_towels(membership, "2026-01-05"),
    )
    .await;
    let adjustments = format!(
        "/api/purchases/{}/lines/{}/price-adjustments",
        deleted["id"], deleted["lines"][0]["id"]
    );
    let adjustment = json!({ "adjusted_on": "2026-01-06", "amount_cents": 100 });
    post(&owner, &adjustments, &adjustment).await;
    delete(&owner, &format!("/api/purchases/{}", deleted["id"])).await;

    post(
        &owner,
        "/api/returns",
        &oil_returned(membership, "2026-01-20", 1000),
    )
    .await;
    post(
        &owner,
        "/api/returns",
        &oil_returned(membership, "2026-03-01", 500),
    )
    .await;
    post(
        &owner,
        "/api/returns",
        &oil_returned(membership, "2025-12-28", 700),
    )
    .await;
    let deleted = post(
        &owner,
        "/api/returns",
        &oil_returned(membership, "2026-01-21", 900),
    )
    .await;
    delete(&owner, &format!("/api/returns/{}", deleted["id"])).await;
    let name = "warehouse_return_receipt.html";
    let wrong = upload(&owner, membership, name, return_receipt_with_wrong_total()).await;
    let wrong: Value = wrong.json().await.unwrap();
    assert_eq!(wrong["return"]["needs_review"], true);
    assert_eq!(wrong["return"]["returned_on"], "2026-11-14");

    let dashboard = owner.get_json("/api/dashboard").await;

    assert_eq!(
        dashboard["price_paid"],
        json!({ "this_month_cents": 32796, "this_year_cents": 34796 })
    );
    assert_eq!(
        dashboard["refunds"],
        json!({ "this_month_cents": 1000, "this_year_cents": 1500 })
    );
    assert_eq!(
        dashboard["price_adjustments"],
        json!({ "this_month_cents": 400, "this_year_cents": 700 })
    );

    // A month later, January's are no longer this month's.
    // By then the Owner has to sign in again.
    installation.pass(chrono::TimeDelta::days(31));
    let owner = installation.owner().await;
    let dashboard = owner.get_json("/api/dashboard").await;
    assert_eq!(
        dashboard["price_paid"],
        json!({ "this_month_cents": 2000, "this_year_cents": 34796 })
    );
    assert_eq!(
        dashboard["refunds"],
        json!({ "this_month_cents": 0, "this_year_cents": 1500 })
    );
    assert_eq!(
        dashboard["price_adjustments"],
        json!({ "this_month_cents": 300, "this_year_cents": 700 })
    );
}

#[tokio::test]
async fn the_dashboard_counts_what_is_kept_and_lists_the_newest_purchases_and_returns() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // Seven purchases of two eggs each, on 1 to 7 January.
    let mut purchases = Vec::new();
    for day in 1..=7 {
        let purchase =
            warehouse_purchase(membership, &format!("2026-01-0{day}"), &[("11", "Eggs", 2)]);
        purchases.push(post(&owner, "/api/purchases", &purchase).await);
    }
    post(
        &owner,
        "/api/purchases",
        &oil_and_towels(membership, "2025-12-01"),
    )
    .await;
    // One bottle of oil goes back and is matched. The other return stays Unmatched.
    let matched = post(
        &owner,
        "/api/returns",
        &oil_returned(membership, "2026-01-08", 1399),
    )
    .await;
    let suggested = owner.get_json("/api/return-lines/unmatched").await;
    let chosen = json!({ "purchase_line_id": suggested[0]["suggested_match"]["id"] });
    let path = format!(
        "/api/returns/{}/lines/{}/match",
        matched["id"], matched["lines"][0]["id"]
    );
    let confirmed = owner.put(&path).json(&chosen).send().await.unwrap();
    assert_eq!(confirmed.status(), 200);
    let unmatched = post(
        &owner,
        "/api/returns",
        &oil_returned(membership, "2026-01-09", 1399),
    )
    .await;

    let dashboard = owner.get_json("/api/dashboard").await;

    // Eggs, olive oil and paper towels: 14, 1 and 1.
    assert_eq!(dashboard["kept"], json!({ "products": 3, "quantity": 16 }));
    let all = owner.get_json("/api/purchases").await;
    assert_eq!(dashboard["recent_purchases"].as_array().unwrap().len(), 5);
    assert_eq!(
        dashboard["recent_purchases"].as_array().unwrap()[..],
        all.as_array().unwrap()[..5]
    );
    assert_eq!(dashboard["recent_purchases"][0]["id"], purchases[6]["id"]);
    assert_eq!(
        dashboard["recent_returns"],
        owner.get_json("/api/returns").await
    );
    assert_eq!(dashboard["recent_returns"][0]["id"], unmatched["id"]);
}
