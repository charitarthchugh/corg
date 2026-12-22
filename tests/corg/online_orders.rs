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

/// Asks to correct an Online Order.
async fn correct(person: &Visitor, purchase: &Value, correction: &Value) -> Response {
    let path = format!("/api/online-orders/{}", purchase["id"]);
    person.put(&path).json(correction).send().await.unwrap()
}

/// The vacuum and towels again, each line with the id it was recorded with.
fn correction(membership: i64, recorded: &Value) -> Value {
    let mut correction = vacuum_and_towels(membership);
    for line in 0..2 {
        correction["lines"][line]["id"] = recorded["lines"][line]["id"].clone();
    }
    correction
}

#[tokio::test]
async fn an_online_order_and_its_lines_can_be_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let gold_star = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    let recorded = record(&owner, &vacuum_and_towels(gold_star)).await;
    let split = json!({ "shipped": 1, "delivered": 2 });
    assert_eq!(progress(&owner, &recorded, 1, split).await.status(), 200);

    // Anyone in the household corrects it: its details, a line, and a line
    // that was left out.
    let member = installation.member("Sam").await;
    let mut correction = correction(executive, &recorded);
    correction["order_number"] = json!("1122334499");
    correction["purchased_on"] = json!("2026-03-03");
    correction["lines"][0]["price_cents"] = json!(27999);
    let dish_soap = json!({ "item_number": "4000789", "name": "Dish Soap", "quantity": 2, "price_cents": 1398 });
    correction["lines"].as_array_mut().unwrap().push(dish_soap);
    correction["shipping_cents"] = json!(0);
    correction["fees_cents"] = json!(100);
    correction["tax_cents"] = json!(3500);
    correction["total_cents"] = json!(38994);
    let response = correct(&member, &recorded, &correction).await;

    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    assert_eq!(corrected["id"], recorded["id"]);
    assert_eq!(corrected["kind"], "online");
    assert_eq!(corrected["order_number"], "1122334499");
    assert_eq!(corrected["purchased_on"], "2026-03-03");
    assert_eq!(corrected["membership"]["name"], "Executive");
    assert_eq!(corrected["shipping_cents"], 0);
    assert_eq!(corrected["fees_cents"], 100);
    assert_eq!(corrected["tax_cents"], 3500);
    assert_eq!(corrected["total_cents"], 38994);
    assert_eq!(corrected["added_by"], NAME);
    let lines = corrected["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["id"], recorded["lines"][0]["id"]);
    assert_eq!(lines[0]["price_cents"], 27999);
    // A line that stays keeps its progress, and a new line starts Ordered.
    assert_eq!(
        lines[1]["progress"],
        json!({ "ordered": 0, "shipped": 1, "delivered": 2, "cancelled": 0 })
    );
    assert_eq!(lines[2]["product"]["name"], "Dish Soap");
    assert_eq!(
        lines[2]["progress"],
        json!({ "ordered": 2, "shipped": 0, "delivered": 0, "cancelled": 0 })
    );
    let path = format!("/api/purchases/{}", recorded["id"]);
    assert_eq!(owner.get_json(&path).await, corrected);
}

#[tokio::test]
async fn correcting_a_quantity_keeps_the_progress_adding_up_to_it() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let recorded = record(&owner, &vacuum_and_towels(membership)).await;
    let towels = async |quantity: i64| {
        let mut correction = correction(membership, &recorded);
        correction["lines"][1]["quantity"] = json!(quantity);
        let response = correct(&owner, &recorded, &correction).await;
        assert_eq!(response.status(), 200);
        response.json::<Value>().await.unwrap()["lines"][1]["progress"].clone()
    };
    let stages = |ordered: i64, shipped: i64, delivered: i64, cancelled: i64| json!({ "ordered": ordered, "shipped": shipped, "delivered": delivered, "cancelled": cancelled });

    // A line that is wholly at one stage stays wholly at it.
    let delivered = json!({ "delivered": 3 });
    assert_eq!(
        progress(&owner, &recorded, 1, delivered).await.status(),
        200
    );
    assert_eq!(towels(5).await, stages(0, 0, 5, 0));
    assert_eq!(towels(3).await, stages(0, 0, 3, 0));

    // Of a split line, what is added is Ordered.
    let split = json!({ "shipped": 1, "delivered": 2 });
    assert_eq!(progress(&owner, &recorded, 1, split).await.status(), 200);
    assert_eq!(towels(5).await, stages(2, 1, 2, 0));
    // What is taken away comes off what is Ordered first, then Shipped,
    // then Cancelled, and off what is Delivered last.
    assert_eq!(towels(4).await, stages(1, 1, 2, 0));
    assert_eq!(towels(2).await, stages(0, 0, 2, 0));
    assert_eq!(towels(1).await, stages(0, 0, 1, 0));
}

#[tokio::test]
async fn a_correction_that_cannot_be_an_online_order_is_refused_and_changes_nothing() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let recorded = record(&owner, &vacuum_and_towels(membership)).await;
    let mut other = vacuum_and_towels(membership);
    other["order_number"] = json!("9988776655");
    let other = record(&owner, &other).await;
    let warehouse_purchase = owner
        .post("/api/purchases")
        .json(&olive_oil(membership))
        .send()
        .await
        .unwrap();
    let warehouse_purchase: Value = warehouse_purchase.json().await.unwrap();
    let refusal = async |purchase: &Value, correction: &Value, status: u16| {
        let response = correct(&owner, purchase, correction).await;
        assert_eq!(response.status(), status);
        response.json::<Value>().await.unwrap()
    };
    let good = correction(membership, &recorded);

    // An order number belongs to one Online Order.
    let mut taken = good.clone();
    taken["order_number"] = json!("9988776655");
    let refused = refusal(&recorded, &taken, 409).await;
    assert_eq!(
        refused["error"],
        "Online Order 9988776655 is already recorded."
    );
    assert_eq!(refused["purchase"]["id"], other["id"]);

    let mut no_number = good.clone();
    no_number["order_number"] = json!(" ");
    let refused = refusal(&recorded, &no_number, 422).await;
    assert_eq!(refused["error"], "Enter the order number.");

    let mut negative = good.clone();
    negative["shipping_cents"] = json!(-1);
    let refused = refusal(&recorded, &negative, 422).await;
    assert_eq!(refused["error"], "The shipping cannot be less than zero.");

    // A Warehouse Purchase is not corrected as an Online Order, nor an
    // Online Order as a Warehouse Purchase.
    let mut unnumbered = vacuum_and_towels(membership);
    unnumbered["order_number"] = json!("5544332211");
    let refused = refusal(&warehouse_purchase, &unnumbered, 422).await;
    assert_eq!(
        refused["error"],
        "Only an Online Order can be corrected this way. Correct a Warehouse Purchase as a Warehouse Purchase, with its warehouse."
    );
    let path = format!("/api/purchases/{}", recorded["id"]);
    let response = owner.put(&path).json(&olive_oil(membership)).send().await;
    let response = response.unwrap();
    assert_eq!(response.status(), 422);
    let refused: Value = response.json().await.unwrap();
    assert_eq!(
        refused["error"],
        "Only a Warehouse Purchase can be corrected this way. Correct an Online Order as an Online Order, with its order number, shipping and fees."
    );

    assert_eq!(owner.get_json(&path).await, recorded);
    assert_eq!(
        refusal(&json!({ "id": 0 }), &good, 404).await["error"],
        "There is no such purchase."
    );
    let visitor = installation.visitor();
    assert_eq!(correct(&visitor, &recorded, &good).await.status(), 401);
}
