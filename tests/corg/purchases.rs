use serde_json::{Value, json};

use crate::support::{Installation, NAME, Visitor};

/// A Warehouse Purchase of olive oil and paper towels.
fn groceries(membership: i64) -> Value {
    json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 3398 },
            { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "price_cents": 1999 },
        ],
        "tax_cents": 205,
        "total_cents": 5602,
    })
}

/// Records a purchase and returns it as Corg answered.
async fn record(person: &Visitor, purchase: &Value) -> Value {
    let response = person
        .post("/api/purchases")
        .json(purchase)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

#[tokio::test]
async fn a_warehouse_purchase_can_be_recorded_and_opened() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let recorded = record(&owner, &groceries(membership)).await;

    let opened = owner
        .get_json(&format!("/api/purchases/{}", recorded["id"]))
        .await;
    assert_eq!(opened, recorded);
    assert_eq!(opened["kind"], "warehouse");
    assert_eq!(opened["purchased_on"], "2026-01-15");
    assert_eq!(opened["warehouse"], "Seattle");
    assert_eq!(
        opened["membership"],
        json!({ "id": membership, "name": "Gold Star" })
    );
    assert_eq!(opened["tax_cents"], 205);
    assert_eq!(opened["total_cents"], 5602);
    assert_eq!(opened["added_by"], NAME);
    let lines = opened["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["product"]["item_number"], "1234567");
    assert_eq!(lines[0]["product"]["name"], "Olive Oil 2 L");
    assert_eq!(lines[0]["quantity"], 2);
    assert_eq!(lines[0]["price_cents"], 3398);
    assert_eq!(lines[1]["product"]["item_number"], "7654321");
    assert_eq!(lines[1]["product"]["name"], "Paper Towels");
    assert_eq!(lines[1]["quantity"], 1);
    assert_eq!(lines[1]["price_cents"], 1999);
}

#[tokio::test]
async fn purchase_lines_with_the_same_item_number_share_one_product() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let first = record(&owner, &groceries(membership)).await;

    let second = record(
        &owner,
        &json!({
            "purchased_on": "2026-02-03",
            "warehouse": "Kirkland",
            "membership_id": membership,
            "lines": [
                { "item_number": " 1234567 ", "name": "OLIVE OIL", "quantity": 1, "price_cents": 1599 },
                { "item_number": "1234567", "quantity": 3, "price_cents": 5097 },
            ],
            "tax_cents": 0,
            "total_cents": 6696,
        }),
    )
    .await;

    let product = &first["lines"][0]["product"];
    assert_eq!(&second["lines"][0]["product"], product);
    assert_eq!(&second["lines"][1]["product"], product);
    assert_ne!(&first["lines"][1]["product"]["id"], &product["id"]);
    let history = owner
        .get_json(&format!("/api/products/{}", product["id"]))
        .await;
    assert_eq!(
        history,
        json!({
            "id": product["id"],
            "item_number": "1234567",
            "name": "Olive Oil 2 L",
            "receipt_name": "Olive Oil 2 L",
            "category": null,
            "is_service": false,
            "purchase_lines": [
                {
                    "id": second["lines"][0]["id"],
                    "purchase": { "id": second["id"], "purchased_on": "2026-02-03", "warehouse": "Kirkland" },
                    "quantity": 1,
                    "price_cents": 1599,
                    "price_paid_cents": 1599,
                },
                {
                    "id": second["lines"][1]["id"],
                    "purchase": { "id": second["id"], "purchased_on": "2026-02-03", "warehouse": "Kirkland" },
                    "quantity": 3,
                    "price_cents": 5097,
                    "price_paid_cents": 5097,
                },
                {
                    "id": first["lines"][0]["id"],
                    "purchase": { "id": first["id"], "purchased_on": "2026-01-15", "warehouse": "Seattle" },
                    "quantity": 2,
                    "price_cents": 3398,
                    "price_paid_cents": 3398,
                },
            ],
        })
    );
}

#[tokio::test]
async fn purchases_are_listed_newest_first_with_their_membership() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let gold_star = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    for (date, membership) in [
        ("2026-01-15", gold_star),
        ("2026-03-02", executive),
        ("2025-12-24", executive),
    ] {
        let mut purchase = groceries(membership);
        purchase["purchased_on"] = json!(date);
        record(&owner, &purchase).await;
    }

    let listed = owner.get_json("/api/purchases").await;

    let shown: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|purchase| {
            (
                purchase["purchased_on"].as_str().unwrap(),
                purchase["membership"]["name"].as_str().unwrap(),
                purchase["warehouse"].as_str().unwrap(),
                purchase["total_cents"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("2026-03-02", "Executive", "Seattle", 5602),
            ("2026-01-15", "Gold Star", "Seattle", 5602),
            ("2025-12-24", "Executive", "Seattle", 5602),
        ]
    );
}

#[tokio::test]
async fn a_purchase_and_its_lines_can_be_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let gold_star = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    let recorded = record(&owner, &groceries(gold_star)).await;
    let path = format!("/api/purchases/{}", recorded["id"]);
    let olive_oil = &recorded["lines"][0];
    let paper_towels = &recorded["lines"][1];

    let response = owner
        .put(&path)
        .json(&json!({
            "purchased_on": "2026-01-16",
            "warehouse": "Tukwila",
            "membership_id": executive,
            "lines": [
                { "id": olive_oil["id"], "item_number": "1234567", "quantity": 1, "price_cents": 1699 },
                { "item_number": "5550001", "name": "Rotisserie Chicken", "quantity": 1, "price_cents": 499 },
            ],
            "tax_cents": 0,
            "total_cents": 2198,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 200);
    let corrected = owner.get_json(&path).await;
    assert_eq!(response.json::<Value>().await.unwrap(), corrected);
    assert_eq!(corrected["purchased_on"], "2026-01-16");
    assert_eq!(corrected["warehouse"], "Tukwila");
    assert_eq!(corrected["membership"]["name"], "Executive");
    assert_eq!(corrected["tax_cents"], 0);
    assert_eq!(corrected["total_cents"], 2198);
    let lines = corrected["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], olive_oil["id"]);
    assert_eq!(lines[0]["product"], olive_oil["product"]);
    assert_eq!(lines[0]["quantity"], 1);
    assert_eq!(lines[0]["price_cents"], 1699);
    assert_eq!(lines[1]["product"]["name"], "Rotisserie Chicken");
    assert_eq!(lines[1]["price_cents"], 499);
    let paper_towels = owner
        .get_json(&format!("/api/products/{}", paper_towels["product"]["id"]))
        .await;
    assert_eq!(paper_towels["purchase_lines"], json!([]));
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

#[tokio::test]
async fn anyone_in_the_household_can_see_and_correct_any_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let membership = sam.add_membership("Sam's Gold Star").await;
    let by_owner = record(&owner, &groceries(membership)).await;
    let by_sam = record(&sam, &groceries(membership)).await;
    assert_eq!(by_sam["added_by"], "Sam");

    for (person, purchase) in [(&sam, &by_owner), (&owner, &by_sam)] {
        let path = format!("/api/purchases/{}", purchase["id"]);
        assert_eq!(&person.get_json(&path).await, purchase);
        let mut correction = groceries(membership);
        correction["warehouse"] = json!("Tukwila");
        correction["lines"] = json!([
            { "id": purchase["lines"][1]["id"], "item_number": "7654321", "quantity": 4, "price_cents": 7996 },
        ]);

        let response = person.put(&path).json(&correction).send().await.unwrap();

        assert_eq!(response.status(), 200);
        let corrected = person.get_json(&path).await;
        assert_eq!(corrected["warehouse"], "Tukwila");
        assert_eq!(corrected["lines"].as_array().unwrap().len(), 1);
        assert_eq!(corrected["lines"][0]["quantity"], 4);
        assert_eq!(corrected["added_by"], purchase["added_by"]);
    }
    for person in [&owner, &sam] {
        let listed = person.get_json("/api/purchases").await;
        assert_eq!(listed.as_array().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn a_purchase_remains_when_the_person_who_added_it_loses_access() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let membership = sam.add_membership("Sam's Gold Star").await;
    let recorded = record(&sam, &groceries(membership)).await;
    let people = owner.get_json("/api/people").await;
    let sam_id = people[1]["id"].as_i64().unwrap();
    assert_eq!(people[1]["name"], "Sam");

    let removed = owner.delete(&format!("/api/people/{sam_id}")).send().await;

    assert_eq!(removed.unwrap().status(), 204);
    let path = format!("/api/purchases/{}", recorded["id"]);
    let mut expected = recorded.clone();
    expected["added_by"] = Value::Null;
    assert_eq!(owner.get_json(&path).await, expected);
    let listed = owner.get_json("/api/purchases").await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["membership"]["name"], "Sam's Gold Star");
    let product = &recorded["lines"][0]["product"];
    let history = owner
        .get_json(&format!("/api/products/{}", product["id"]))
        .await;
    assert_eq!(history["purchase_lines"].as_array().unwrap().len(), 1);
    let corrected = owner.put(&path).json(&groceries(membership)).send().await;
    assert_eq!(corrected.unwrap().status(), 200);
}

#[tokio::test]
async fn a_corrected_line_can_move_to_another_product() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let recorded = record(&owner, &groceries(membership)).await;
    let mut correction = groceries(membership);
    correction["lines"] = json!([
        { "id": recorded["lines"][0]["id"], "item_number": "7654321", "quantity": 2, "price_cents": 3398 },
        { "id": recorded["lines"][1]["id"], "item_number": "7654321", "quantity": 1, "price_cents": 1999 },
    ]);

    let response = owner
        .put(&format!("/api/purchases/{}", recorded["id"]))
        .json(&correction)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    assert_eq!(corrected["lines"][0]["id"], recorded["lines"][0]["id"]);
    assert_eq!(
        corrected["lines"][0]["product"],
        recorded["lines"][1]["product"]
    );
    assert_eq!(
        corrected["lines"][1]["product"],
        recorded["lines"][1]["product"]
    );
}

#[tokio::test]
async fn money_is_kept_to_the_exact_cent() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // Floating point cannot hold these: the nearest doubles are a cent away.
    let mut purchase = groceries(membership);
    purchase["lines"][0]["price_cents"] = json!(9_007_199_254_740_993_i64);
    purchase["tax_cents"] = json!(72_057_594_037_927_937_i64);
    purchase["total_cents"] = json!(81_064_793_292_668_931_i64);

    let recorded = record(&owner, &purchase).await;

    let opened = owner
        .get_json(&format!("/api/purchases/{}", recorded["id"]))
        .await;
    assert_eq!(
        opened["lines"][0]["price_cents"].as_i64(),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(opened["tax_cents"].as_i64(), Some(72_057_594_037_927_937));
    assert_eq!(opened["total_cents"].as_i64(), Some(81_064_793_292_668_931));
    let listed = owner.get_json("/api/purchases").await;
    assert_eq!(
        listed[0]["total_cents"].as_i64(),
        Some(81_064_793_292_668_931)
    );
}

#[tokio::test]
async fn a_purchase_that_makes_no_sense_is_refused_with_the_reason() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let recorded = record(&owner, &groceries(membership)).await;
    let change = |pointer: &str, value: Value| {
        let mut purchase = groceries(membership);
        *purchase.pointer_mut(pointer).unwrap() = value;
        purchase
    };
    let wrong = [
        change("/purchased_on", json!("15 January")),
        change("/purchased_on", json!("2026-02-30")),
        change("/warehouse", json!("  ")),
        change("/membership_id", json!(membership + 1)),
        change("/lines", json!([])),
        change("/lines/0/item_number", json!("")),
        change("/lines/0/item_number", json!("9999999")).tap_remove_name(),
        change("/lines/0/quantity", json!(0)),
        change("/lines/0/quantity", json!(-1)),
        change("/lines/0/price_cents", json!(-1)),
        change("/lines/0/price_cents", json!(33.98)),
        change("/tax_cents", json!(-205)),
        change("/tax_cents", json!(2.05)),
        change("/total_cents", json!(-1)),
        change("/total_cents", json!("56.02")),
    ];

    for purchase in &wrong {
        let added = owner.post("/api/purchases").json(purchase);
        let corrected = owner
            .put(&format!("/api/purchases/{}", recorded["id"]))
            .json(purchase);
        for request in [added, corrected] {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 422, "{purchase}");
            assert!(!response.text().await.unwrap().is_empty(), "{purchase}");
        }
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
    let unchanged = owner
        .get_json(&format!("/api/purchases/{}", recorded["id"]))
        .await;
    assert_eq!(unchanged, recorded);
}

trait TapRemoveName {
    fn tap_remove_name(self) -> Self;
}

impl TapRemoveName for Value {
    /// Leaves the first line without a name for its product.
    fn tap_remove_name(mut self) -> Self {
        self["lines"][0].as_object_mut().unwrap().remove("name");
        self
    }
}

#[tokio::test]
async fn a_correction_cannot_take_a_line_from_another_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let first = record(&owner, &groceries(membership)).await;
    let second = record(&owner, &groceries(membership)).await;
    let mut correction = groceries(membership);
    correction["lines"][0]["id"] = first["lines"][0]["id"].clone();

    let response = owner
        .put(&format!("/api/purchases/{}", second["id"]))
        .json(&correction)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 422);
    for purchase in [first, second] {
        let opened = owner
            .get_json(&format!("/api/purchases/{}", purchase["id"]))
            .await;
        assert_eq!(opened, purchase);
    }
}

#[tokio::test]
async fn a_purchase_or_product_that_does_not_exist_is_not_found() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    for request in [
        owner.get("/api/purchases/41"),
        owner.put("/api/purchases/41").json(&groceries(membership)),
        owner.get("/api/products/41"),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 404);
    }
}

#[tokio::test]
async fn purchases_and_products_are_refused_to_people_who_are_not_signed_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let recorded = record(&owner, &groceries(membership)).await;
    let visitor = installation.visitor();
    let purchase = format!("/api/purchases/{}", recorded["id"]);
    let product = format!("/api/products/{}", recorded["lines"][0]["product"]["id"]);

    for request in [
        visitor.get("/api/purchases"),
        visitor.post("/api/purchases").json(&groceries(membership)),
        visitor.get(&purchase),
        visitor.put(&purchase).json(&groceries(membership)),
        visitor.get(&product),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 401);
    }
}

#[tokio::test]
async fn a_line_without_a_quantity_is_for_one() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let mut purchase = groceries(membership);
    purchase["lines"][0]
        .as_object_mut()
        .unwrap()
        .remove("quantity");

    let recorded = record(&owner, &purchase).await;

    assert_eq!(recorded["lines"][0]["quantity"], 1);
    let a_return = json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "refund_cents": 1699 }],
        "refund_total_cents": 1699,
    });
    let response = owner.post("/api/returns").json(&a_return).send().await;
    let response = response.unwrap();
    assert_eq!(response.status(), 201);
    let a_return: Value = response.json().await.unwrap();
    assert_eq!(a_return["lines"][0]["quantity"], 1);
}
