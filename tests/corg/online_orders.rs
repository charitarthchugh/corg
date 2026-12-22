use reqwest::Response;
use serde_json::{Value, json};

use crate::support::{Installation, NAME, Visitor};

/// An Online Order of a robot vacuum and three packs of bath towels.
fn vacuum_and_towels(membership: i64) -> Value {
    json!({
        "order_number": "1122334455",
        "purchased_on": "2026-03-02",
        "membership_id": membership,
        "lines": [
            { "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999 },
            { "item_number": "4000456", "name": "Bath Towels 6-pack", "quantity": 3, "price_cents": 5997 },
        ],
        "shipping_cents": 599,
        "fees_cents": 250,
        "tax_cents": 3690,
        "total_cents": 40535,
    })
}

/// A Warehouse Purchase of olive oil.
fn olive_oil(membership: i64) -> Value {
    json!({
        "purchased_on": "2026-03-05",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 3398 },
        ],
        "tax_cents": 0,
        "total_cents": 3398,
    })
}

/// Changes the progress of a purchase line.
async fn progress(person: &Visitor, purchase: &Value, line: usize, progress: Value) -> Response {
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        purchase["id"], purchase["lines"][line]["id"]
    );
    person.put(&path).json(&progress).send().await.unwrap()
}

/// Records an Online Order and returns it as Corg answered.
async fn record(person: &Visitor, order: &Value) -> Value {
    let response = person
        .post("/api/online-orders")
        .json(order)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

#[tokio::test]
async fn an_online_order_can_be_recorded_and_opened() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let recorded = record(&owner, &vacuum_and_towels(membership)).await;

    let opened = owner
        .get_json(&format!("/api/purchases/{}", recorded["id"]))
        .await;
    assert_eq!(opened, recorded);
    assert_eq!(opened["kind"], "online");
    assert_eq!(opened["order_number"], "1122334455");
    assert_eq!(opened["purchased_on"], "2026-03-02");
    assert_eq!(opened.get("warehouse"), None);
    assert_eq!(
        opened["membership"],
        json!({ "id": membership, "name": "Gold Star" })
    );
    assert_eq!(opened["shipping_cents"], 599);
    assert_eq!(opened["fees_cents"], 250);
    assert_eq!(opened["tax_cents"], 3690);
    assert_eq!(opened["total_cents"], 40535);
    assert_eq!(opened["added_by"], NAME);
    let lines = opened["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["product"]["item_number"], "4000123");
    assert_eq!(lines[0]["product"]["name"], "Robot Vacuum");
    assert_eq!(lines[0]["quantity"], 1);
    assert_eq!(lines[0]["price_cents"], 29999);
    assert_eq!(lines[1]["product"]["name"], "Bath Towels 6-pack");
    assert_eq!(lines[1]["quantity"], 3);
    assert_eq!(lines[1]["price_cents"], 5997);
}

#[tokio::test]
async fn a_second_purchase_with_the_same_order_number_is_refused_with_a_link_to_the_first() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let first = record(&owner, &vacuum_and_towels(membership)).await;
    let mut again = vacuum_and_towels(membership);
    again["order_number"] = json!(" 1122334455 ");
    again["purchased_on"] = json!("2026-03-09");

    let response = sam
        .post("/api/online-orders")
        .json(&again)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 409);
    let refusal: Value = response.json().await.unwrap();
    assert!(
        refusal["error"].as_str().unwrap().contains("1122334455"),
        "{refusal}"
    );
    assert_eq!(refusal["purchase"]["id"], first["id"]);
    let listed = owner.get_json("/api/purchases").await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let opened = owner
        .get_json(&format!("/api/purchases/{}", first["id"]))
        .await;
    assert_eq!(opened, first);

    again["order_number"] = json!("1122334456");
    record(&sam, &again).await;
}

#[tokio::test]
async fn every_line_of_a_new_online_order_is_ordered() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let recorded = record(&owner, &vacuum_and_towels(membership)).await;

    assert_eq!(
        recorded["lines"][0]["progress"],
        json!({ "ordered": 1, "shipped": 0, "delivered": 0, "cancelled": 0 })
    );
    assert_eq!(
        recorded["lines"][1]["progress"],
        json!({ "ordered": 3, "shipped": 0, "delivered": 0, "cancelled": 0 })
    );
}

#[tokio::test]
async fn each_line_progresses_separately() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;

    let response = progress(&sam, &order, 0, json!({ "shipped": 1 })).await;

    assert_eq!(response.status(), 200);
    let changed: Value = response.json().await.unwrap();
    let opened = owner
        .get_json(&format!("/api/purchases/{}", order["id"]))
        .await;
    assert_eq!(opened, changed);
    assert_eq!(
        opened["lines"][0]["progress"],
        json!({ "ordered": 0, "shipped": 1, "delivered": 0, "cancelled": 0 })
    );
    assert_eq!(opened["lines"][1], order["lines"][1]);

    let response = progress(&owner, &order, 1, json!({ "cancelled": 3 })).await;

    assert_eq!(response.status(), 200);
    let opened = owner
        .get_json(&format!("/api/purchases/{}", order["id"]))
        .await;
    assert_eq!(opened["lines"][0], changed["lines"][0]);
    assert_eq!(
        opened["lines"][1]["progress"],
        json!({ "ordered": 0, "shipped": 0, "delivered": 0, "cancelled": 3 })
    );
}

#[tokio::test]
async fn part_of_a_lines_quantity_progresses_separately_in_a_split_shipment() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;

    let first_box = progress(&owner, &order, 1, json!({ "ordered": 1, "shipped": 2 })).await;

    assert_eq!(first_box.status(), 200);
    let opened: Value = first_box.json().await.unwrap();
    assert_eq!(opened["lines"][1]["quantity"], 3);
    assert_eq!(
        opened["lines"][1]["progress"],
        json!({ "ordered": 1, "shipped": 2, "delivered": 0, "cancelled": 0 })
    );

    let second_box = progress(
        &owner,
        &order,
        1,
        json!({ "ordered": 0, "shipped": 1, "delivered": 2, "cancelled": 0 }),
    )
    .await;

    assert_eq!(second_box.status(), 200);
    let opened = owner
        .get_json(&format!("/api/purchases/{}", order["id"]))
        .await;
    assert_eq!(
        opened["lines"][1]["progress"],
        json!({ "ordered": 0, "shipped": 1, "delivered": 2, "cancelled": 0 })
    );
}

#[tokio::test]
async fn progress_set_by_mistake_can_be_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;
    let path = format!("/api/purchases/{}", order["id"]);

    for mistake in [
        json!({ "cancelled": 3 }),
        json!({ "delivered": 3 }),
        json!({ "shipped": 1, "delivered": 2 }),
    ] {
        assert_eq!(progress(&owner, &order, 1, mistake).await.status(), 200);
        assert_ne!(owner.get_json(&path).await, order);

        let corrected = progress(&owner, &order, 1, json!({ "ordered": 3 })).await;

        assert_eq!(corrected.status(), 200);
        assert_eq!(owner.get_json(&path).await, order);
    }
}

#[tokio::test]
async fn progress_that_does_not_account_for_the_whole_quantity_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;

    for wrong in [
        json!({}),
        json!({ "shipped": 2 }),
        json!({ "shipped": 2, "delivered": 2 }),
        json!({ "shipped": 4, "delivered": -1 }),
        json!({ "shipped": 1.5, "delivered": 1.5 }),
        json!({ "shipped": "all" }),
    ] {
        let response = progress(&owner, &order, 1, wrong.clone()).await;
        assert_eq!(response.status(), 422, "{wrong}");
        assert!(!response.text().await.unwrap().is_empty(), "{wrong}");
    }

    let opened = owner
        .get_json(&format!("/api/purchases/{}", order["id"]))
        .await;
    assert_eq!(opened, order);
}

#[tokio::test]
async fn only_the_lines_of_an_online_order_have_progress() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;
    let response = owner
        .post("/api/purchases")
        .json(&olive_oil(membership))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let warehouse_purchase: Value = response.json().await.unwrap();
    assert_eq!(warehouse_purchase["lines"][0].get("progress"), None);

    let refused = progress(&owner, &warehouse_purchase, 0, json!({ "delivered": 2 })).await;

    assert_eq!(refused.status(), 422);
    // A line is reached only through its own purchase.
    let line = &warehouse_purchase["lines"][0]["id"];
    for path in [
        format!("/api/purchases/{}/lines/{line}/progress", order["id"]),
        format!("/api/purchases/{}/lines/0/progress", order["id"]),
        format!("/api/purchases/0/lines/{line}/progress"),
    ] {
        let response = owner.put(&path).json(&json!({ "delivered": 2 }));
        assert_eq!(response.send().await.unwrap().status(), 404, "{path}");
    }
    for purchase in [order, warehouse_purchase] {
        let opened = owner
            .get_json(&format!("/api/purchases/{}", purchase["id"]))
            .await;
        assert_eq!(opened, purchase);
    }
}

#[tokio::test]
async fn online_orders_and_warehouse_purchases_are_listed_together_and_told_apart() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;
    let mut with_oil = vacuum_and_towels(membership);
    with_oil["order_number"] = json!("1122334456");
    with_oil["purchased_on"] = json!("2026-03-07");
    with_oil["lines"] = json!([
        { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "price_cents": 1699 },
    ]);
    let later_order = record(&owner, &with_oil).await;
    let response = owner
        .post("/api/purchases")
        .json(&olive_oil(membership))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let warehouse_purchase: Value = response.json().await.unwrap();

    let listed = owner.get_json("/api/purchases").await;

    let gold_star = json!({ "id": membership, "name": "Gold Star" });
    assert_eq!(
        listed,
        json!([
            {
                "id": later_order["id"],
                "kind": "online",
                "purchased_on": "2026-03-07",
                "order_number": "1122334456",
                "membership": gold_star,
                "total_cents": 40535,
                "needs_review": false,
            },
            {
                "id": warehouse_purchase["id"],
                "kind": "warehouse",
                "purchased_on": "2026-03-05",
                "warehouse": "Seattle",
                "membership": gold_star,
                "total_cents": 3398,
                "needs_review": false,
            },
            {
                "id": order["id"],
                "kind": "online",
                "purchased_on": "2026-03-02",
                "order_number": "1122334455",
                "membership": gold_star,
                "total_cents": 40535,
                "needs_review": false,
            },
        ])
    );
    // A product bought both ways shows which purchase each line is on.
    let product = &warehouse_purchase["lines"][0]["product"];
    assert_eq!(&later_order["lines"][0]["product"], product);
    let history = owner
        .get_json(&format!("/api/products/{}", product["id"]))
        .await;
    assert_eq!(
        history["purchase_lines"][0]["purchase"],
        json!({ "id": later_order["id"], "purchased_on": "2026-03-07", "order_number": "1122334456" })
    );
    assert_eq!(
        history["purchase_lines"][1]["purchase"],
        json!({ "id": warehouse_purchase["id"], "purchased_on": "2026-03-05", "warehouse": "Seattle" })
    );
}

#[tokio::test]
async fn an_online_order_that_makes_no_sense_is_refused_with_the_reason() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let change = |pointer: &str, value: Value| {
        let mut order = vacuum_and_towels(membership);
        *order.pointer_mut(pointer).unwrap() = value;
        order
    };
    let mut with_an_existing_line = vacuum_and_towels(membership);
    with_an_existing_line["lines"][0]["id"] = json!(1);
    let mut without_order_number = vacuum_and_towels(membership);
    without_order_number
        .as_object_mut()
        .unwrap()
        .remove("order_number");

    for order in [
        without_order_number,
        change("/order_number", json!("  ")),
        change("/purchased_on", json!("2 March")),
        change("/membership_id", json!(membership + 1)),
        change("/lines", json!([])),
        change("/lines/0/item_number", json!("")),
        change("/lines/0/quantity", json!(0)),
        change("/lines/0/price_cents", json!(-1)),
        with_an_existing_line,
        change("/shipping_cents", json!(-599)),
        change("/shipping_cents", json!(5.99)),
        change("/fees_cents", json!(-1)),
        change("/fees_cents", json!("2.50")),
        change("/tax_cents", json!(-1)),
        change("/total_cents", json!(-1)),
    ] {
        let response = owner
            .post("/api/online-orders")
            .json(&order)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 422, "{order}");
        assert!(!response.text().await.unwrap().is_empty(), "{order}");
    }

    let listed = owner.get_json("/api/purchases").await;
    assert_eq!(listed, json!([]));
    // A refused order leaves its order number free.
    record(&owner, &vacuum_and_towels(membership)).await;
}

#[tokio::test]
async fn an_online_order_is_not_turned_into_a_warehouse_purchase_by_a_correction() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;
    let path = format!("/api/purchases/{}", order["id"]);

    let response = owner.put(&path).json(&olive_oil(membership)).send().await;

    assert_eq!(response.unwrap().status(), 422);
    assert_eq!(owner.get_json(&path).await, order);
}

#[tokio::test]
async fn online_orders_and_progress_are_refused_to_people_who_are_not_signed_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, &vacuum_and_towels(membership)).await;
    let visitor = installation.visitor();
    let mut another = vacuum_and_towels(membership);
    another["order_number"] = json!("1122334456");

    let recorded = visitor.post("/api/online-orders").json(&another).send();
    assert_eq!(recorded.await.unwrap().status(), 401);
    let changed = progress(&visitor, &order, 0, json!({ "shipped": 1 })).await;
    assert_eq!(changed.status(), 401);

    let listed = owner.get_json("/api/purchases").await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let opened = owner
        .get_json(&format!("/api/purchases/{}", order["id"]))
        .await;
    assert_eq!(opened, order);
}
