use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

/// An installation with a signed-in Owner and a Warehouse Purchase of olive
/// oil, with a Price Paid of 27.98 after its discount, and paper towels.
async fn household() -> (Installation, Visitor, Value) {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let response = owner
        .post("/api/purchases")
        .json(&json!({
            "purchased_on": "2026-01-15",
            "warehouse": "Seattle",
            "membership_id": membership,
            "lines": [
                { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 3398, "discount_cents": 600 },
                { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "price_cents": 1999 },
            ],
            "tax_cents": 205,
            "total_cents": 5002,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let purchase = response.json().await.unwrap();
    (installation, owner, purchase)
}

/// Where the Price Adjustments of a purchase line are recorded.
fn adjustments_of(purchase: &Value, line: usize) -> String {
    format!(
        "/api/purchases/{}/lines/{}/price-adjustments",
        purchase["id"], purchase["lines"][line]["id"]
    )
}

/// Records a Price Adjustment and returns the purchase as Corg then shows it.
async fn adjust(person: &Visitor, purchase: &Value, line: usize, adjustment: Value) -> Value {
    let response = person
        .post(&adjustments_of(purchase, line))
        .json(&adjustment)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201, "{adjustment}");
    let adjusted: Value = response.json().await.unwrap();
    let opened = person
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(opened, adjusted);
    opened
}

/// Asserts that Corg refused a request and told the person why.
async fn assert_refused(response: reqwest::Response, status: u16, reason: &str) {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    let error = body["error"].as_str().unwrap();
    assert!(error.contains(reason), "{error}");
}

#[tokio::test]
async fn a_price_adjustment_appears_with_its_purchase_line_beside_price_paid() {
    let (_installation, owner, purchase) = household().await;
    assert_eq!(purchase["lines"][0]["price_adjustments"], json!([]));
    assert_eq!(purchase["lines"][0]["price_adjustments_cents"], 0);

    let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });
    let adjusted = adjust(&owner, &purchase, 0, adjustment).await;

    let line = &adjusted["lines"][0];
    let adjustments = line["price_adjustments"].as_array().unwrap();
    assert_eq!(adjustments.len(), 1);
    assert_eq!(adjustments[0]["adjusted_on"], "2026-01-29");
    assert_eq!(adjustments[0]["amount_cents"], 400);
    assert_eq!(line["price_adjustments_cents"], 400);
    // Price Paid is what the line cost after discounts, as before.
    assert_eq!(line["price_paid_cents"], 2798);
    assert_eq!(adjusted["lines"][1]["price_adjustments"], json!([]));
    assert_eq!(adjusted["lines"][1]["price_adjustments_cents"], 0);
    assert_eq!(adjusted["lines"][1]["price_paid_cents"], 1999);
}

#[tokio::test]
async fn a_price_adjustment_never_changes_the_quantity_kept() {
    let (_installation, owner, purchase) = household().await;
    let kept = owner.get_json("/api/kept").await;
    let kept_quantities: Vec<_> = kept
        .as_array()
        .unwrap()
        .iter()
        .map(|product| {
            (
                product["product"]["name"].clone(),
                product["kept_quantity"].clone(),
            )
        })
        .collect();
    assert_eq!(
        kept_quantities,
        [
            (json!("Olive Oil 2 L"), json!(2)),
            (json!("Paper Towels"), json!(1))
        ]
    );

    // Even all the money back leaves the goods Kept.
    let all = json!({ "adjusted_on": "2026-01-29", "amount_cents": 2798 });
    let adjusted = adjust(&owner, &purchase, 0, all).await;

    assert_eq!(adjusted["lines"][0]["quantity"], 2);
    assert_eq!(owner.get_json("/api/kept").await, kept);
}

#[tokio::test]
async fn price_adjustments_that_total_more_than_was_paid_for_the_line_are_refused() {
    let (_installation, owner, purchase) = household().await;
    let first = json!({ "adjusted_on": "2026-01-20", "amount_cents": 2000 });
    adjust(&owner, &purchase, 0, first).await;

    // 27.98 was paid for the line, so 7.98 more can come back and 7.99 cannot.
    let too_much = json!({ "adjusted_on": "2026-01-29", "amount_cents": 799 });
    let response = owner
        .post(&adjustments_of(&purchase, 0))
        .json(&too_much)
        .send()
        .await
        .unwrap();
    assert_refused(
        response,
        422,
        "The Price Adjustments on the purchase line for item number 1234567 would be $27.99 in total. That is more than the $27.98 paid for it.",
    )
    .await;
    let opened = owner
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(opened["lines"][0]["price_adjustments_cents"], 2000);

    let the_rest = json!({ "adjusted_on": "2026-01-29", "amount_cents": 798 });
    let adjusted = adjust(&owner, &purchase, 0, the_rest).await;
    assert_eq!(adjusted["lines"][0]["price_adjustments_cents"], 2798);
    assert_eq!(
        adjusted["lines"][0]["price_adjustments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn what_was_paid_for_a_line_is_its_price_after_its_share_of_an_order_wide_discount() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    // Two lines of 20.00 share a discount of 10.00, so 15.00 is paid for each.
    let response = owner
        .post("/api/purchases")
        .json(&json!({
            "purchased_on": "2026-01-15",
            "warehouse": "Seattle",
            "membership_id": membership,
            "lines": [
                { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "price_cents": 2000 },
                { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "price_cents": 2000 },
            ],
            "order_discount_cents": 1000,
            "tax_cents": 0,
            "total_cents": 3000,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let purchase: Value = response.json().await.unwrap();

    let response = owner
        .post(&adjustments_of(&purchase, 0))
        .json(&json!({ "adjusted_on": "2026-01-29", "amount_cents": 1501 }))
        .send()
        .await
        .unwrap();
    assert_refused(response, 422, "more than the $15.00 paid for it").await;
    let all = json!({ "adjusted_on": "2026-01-29", "amount_cents": 1500 });
    adjust(&owner, &purchase, 0, all).await;
}

#[tokio::test]
async fn a_price_adjustment_needs_a_date_and_an_amount_of_more_than_zero() {
    let (_installation, owner, purchase) = household().await;
    let cases = [
        (
            json!({ "adjusted_on": "29 January", "amount_cents": 400 }),
            "Enter the date of the Price Adjustment",
        ),
        (
            json!({ "adjusted_on": "2026-01-29", "amount_cents": 0 }),
            "more than zero",
        ),
        (
            json!({ "adjusted_on": "2026-01-29", "amount_cents": -400 }),
            "more than zero",
        ),
    ];
    for (adjustment, reason) in cases {
        let response = owner
            .post(&adjustments_of(&purchase, 0))
            .json(&adjustment)
            .send()
            .await
            .unwrap();
        assert_refused(response, 422, reason).await;
    }
    let opened = owner
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(opened["lines"][0]["price_adjustments"], json!([]));
}

#[tokio::test]
async fn a_price_adjustment_can_be_corrected() {
    let (_installation, owner, purchase) = household().await;
    let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });
    let adjusted = adjust(&owner, &purchase, 0, adjustment).await;
    let recorded = &adjusted["lines"][0]["price_adjustments"][0];
    let path = format!("{}/{}", adjustments_of(&purchase, 0), recorded["id"]);

    let response = owner
        .put(&path)
        .json(&json!({ "adjusted_on": "2026-02-02", "amount_cents": 550 }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    assert_eq!(
        corrected["lines"][0]["price_adjustments"],
        json!([{ "id": recorded["id"], "adjusted_on": "2026-02-02", "amount_cents": 550 }])
    );
    assert_eq!(corrected["lines"][0]["price_adjustments_cents"], 550);

    // A correction is held to what was paid for the line too.
    let response = owner
        .put(&path)
        .json(&json!({ "adjusted_on": "2026-02-02", "amount_cents": 2799 }))
        .send()
        .await
        .unwrap();
    assert_refused(response, 422, "more than the $27.98 paid for it").await;
    let opened = owner
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(opened, corrected);
}

#[tokio::test]
async fn a_price_adjustment_can_be_removed() {
    let (_installation, owner, purchase) = household().await;
    let kept = json!({ "adjusted_on": "2026-01-20", "amount_cents": 100 });
    adjust(&owner, &purchase, 0, kept).await;
    let mistake = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });
    let adjusted = adjust(&owner, &purchase, 0, mistake).await;
    let recorded = &adjusted["lines"][0]["price_adjustments"];
    assert_eq!(recorded[1]["amount_cents"], 400);
    let path = format!("{}/{}", adjustments_of(&purchase, 0), recorded[1]["id"]);

    let response = owner.delete(&path).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let removed: Value = response.json().await.unwrap();
    assert_eq!(
        removed["lines"][0]["price_adjustments"],
        json!([recorded[0]])
    );
    assert_eq!(removed["lines"][0]["price_adjustments_cents"], 100);
    assert_eq!(removed["lines"][0]["price_paid_cents"], 2798);
    let opened = owner
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(opened, removed);

    let again = owner.delete(&path).send().await.unwrap();
    assert_refused(again, 404, "There is no such Price Adjustment.").await;
}

#[tokio::test]
async fn a_price_adjustment_belongs_to_one_purchase_line() {
    let (_installation, owner, purchase) = household().await;
    let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });
    let adjusted = adjust(&owner, &purchase, 0, adjustment.clone()).await;
    let id = &adjusted["lines"][0]["price_adjustments"][0]["id"];
    let purchase_id = &purchase["id"];
    let other_line = &purchase["lines"][1]["id"];

    let no_line = format!("/api/purchases/{purchase_id}/lines/0/price-adjustments");
    let response = owner.post(&no_line).json(&adjustment).send().await.unwrap();
    assert_refused(response, 404, "There is no such purchase line.").await;
    let no_purchase = format!(
        "/api/purchases/0/lines/{}/price-adjustments",
        purchase["lines"][0]["id"]
    );
    let response = owner
        .post(&no_purchase)
        .json(&adjustment)
        .send()
        .await
        .unwrap();
    assert_refused(response, 404, "There is no such purchase line.").await;

    // The adjustment is on the olive oil, not on the paper towels.
    let on_other_line =
        format!("/api/purchases/{purchase_id}/lines/{other_line}/price-adjustments/{id}");
    let response = owner
        .put(&on_other_line)
        .json(&adjustment)
        .send()
        .await
        .unwrap();
    assert_refused(response, 404, "There is no such Price Adjustment.").await;
    let response = owner.delete(&on_other_line).send().await.unwrap();
    assert_refused(response, 404, "There is no such Price Adjustment.").await;
    let opened = owner
        .get_json(&format!("/api/purchases/{purchase_id}"))
        .await;
    assert_eq!(opened, adjusted);
}

/// The purchase of [`household`] as a person sends it to correct it, with
/// another price for the olive oil.
fn correction(purchase: &Value, olive_oil_price_cents: i64) -> Value {
    json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": purchase["membership"]["id"],
        "lines": [
            { "id": purchase["lines"][0]["id"], "item_number": "1234567", "quantity": 2, "price_cents": olive_oil_price_cents, "discount_cents": 600 },
            { "id": purchase["lines"][1]["id"], "item_number": "7654321", "quantity": 1, "price_cents": 1999 },
        ],
        "tax_cents": 205,
        "total_cents": 5002,
    })
}

#[tokio::test]
async fn a_purchase_line_cannot_be_corrected_to_cost_less_than_its_price_adjustments() {
    let (_installation, owner, purchase) = household().await;
    let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });
    let adjusted = adjust(&owner, &purchase, 0, adjustment).await;
    let path = format!("/api/purchases/{}", purchase["id"]);

    // At 9.99 with 6.00 off, 3.99 is paid for the line: less than the 4.00 back.
    let response = owner
        .put(&path)
        .json(&correction(&purchase, 999))
        .send()
        .await
        .unwrap();
    assert_refused(
        response,
        422,
        "The Price Adjustments on the purchase line for item number 1234567 would be $4.00 in total. That is more than the $3.99 paid for it.",
    )
    .await;
    assert_eq!(owner.get_json(&path).await, adjusted);

    let response = owner
        .put(&path)
        .json(&correction(&purchase, 1000))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    assert_eq!(corrected["lines"][0]["price_paid_cents"], 400);
    assert_eq!(corrected["lines"][0]["price_adjustments_cents"], 400);
}

#[tokio::test]
async fn removing_a_purchase_line_removes_its_price_adjustments() {
    let (_installation, owner, purchase) = household().await;
    let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });
    adjust(&owner, &purchase, 0, adjustment).await;
    let mut without_olive_oil = correction(&purchase, 3398);
    without_olive_oil["lines"].as_array_mut().unwrap().remove(0);

    let response = owner
        .put(&format!("/api/purchases/{}", purchase["id"]))
        .json(&without_olive_oil)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 200);
    let corrected: Value = response.json().await.unwrap();
    let lines = corrected["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["price_adjustments"], json!([]));
}

#[tokio::test]
async fn a_price_adjustment_can_be_recorded_on_a_line_of_an_online_order() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let response = owner
        .post("/api/online-orders")
        .json(&json!({
            "order_number": "1122334455",
            "purchased_on": "2026-03-02",
            "membership_id": membership,
            "lines": [
                { "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999 },
            ],
            "shipping_cents": 599,
            "fees_cents": 0,
            "tax_cents": 3000,
            "total_cents": 33598,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let order: Value = response.json().await.unwrap();

    let adjustment = json!({ "adjusted_on": "2026-03-20", "amount_cents": 5000 });
    let adjusted = adjust(&owner, &order, 0, adjustment).await;

    assert_eq!(adjusted["lines"][0]["price_adjustments_cents"], 5000);
    assert_eq!(adjusted["lines"][0]["price_paid_cents"], 29999);
    assert_eq!(
        adjusted["lines"][0]["progress"],
        order["lines"][0]["progress"]
    );
}

#[tokio::test]
async fn a_member_records_price_adjustments_and_a_visitor_does_not() {
    let (installation, _owner, purchase) = household().await;
    let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 400 });

    let visitor = installation.visitor();
    let response = visitor
        .post(&adjustments_of(&purchase, 0))
        .json(&adjustment)
        .send()
        .await
        .unwrap();
    assert_refused(response, 401, "Sign in first.").await;

    let member = installation.member("Sam").await;
    let adjusted = adjust(&member, &purchase, 0, adjustment).await;
    let path = format!(
        "{}/{}",
        adjustments_of(&purchase, 0),
        adjusted["lines"][0]["price_adjustments"][0]["id"]
    );
    for response in [
        visitor
            .put(&path)
            .json(&json!({ "adjusted_on": "2026-01-29", "amount_cents": 1 }))
            .send()
            .await
            .unwrap(),
        visitor.delete(&path).send().await.unwrap(),
    ] {
        assert_refused(response, 401, "Sign in first.").await;
    }
    assert_eq!(member.delete(&path).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn a_line_with_price_adjustments_cannot_be_cancelled_down_to_less_than_they_gave_back() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = json!({
        "order_number": "1122334455",
        "purchased_on": "2026-03-02",
        "membership_id": membership,
        "lines": [
            { "item_number": "4000456", "name": "Bath Towel", "quantity": 4, "price_cents": 4000 },
        ],
        "shipping_cents": 0,
        "fees_cents": 0,
        "tax_cents": 0,
        "total_cents": 4000,
    });
    let response = owner.post("/api/online-orders").json(&order).send().await;
    let order: Value = response.unwrap().json().await.unwrap();
    let adjustment = json!({ "adjusted_on": "2026-03-10", "amount_cents": 2500 });
    adjust(&owner, &order, 0, adjustment).await;
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        order["id"], order["lines"][0]["id"]
    );

    // Two towels Cancelled leaves 20.00 paid, less than the 25.00 given back.
    let progress = json!({ "delivered": 2, "cancelled": 2 });
    let response = owner.put(&path).json(&progress).send().await.unwrap();

    assert_refused(
        response,
        422,
        "The Price Adjustments on the purchase line for item number 4000456 would be $25.00 in total. That is more than the $20.00 paid for it.",
    )
    .await;
    let progress = json!({ "delivered": 3, "cancelled": 1 });
    let response = owner.put(&path).json(&progress).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn people_adjusting_at_once_cannot_get_back_more_than_was_paid_for_the_line() {
    let (installation, owner, purchase) = household().await;
    let member = installation.member("Sam").await;

    // Eight adjustments of 9.00 at once, on a line that cost 27.98.
    let mut attempts = tokio::task::JoinSet::new();
    for attempt in 0..8 {
        let person = if attempt % 2 == 0 { &owner } else { &member };
        let adjustment = json!({ "adjusted_on": "2026-01-29", "amount_cents": 900 });
        let request = person.post(&adjustments_of(&purchase, 0)).json(&adjustment);
        attempts.spawn(request.send());
    }
    let mut statuses = Vec::new();
    while let Some(response) = attempts.join_next().await {
        statuses.push(response.unwrap().unwrap().status().as_u16());
    }

    statuses.sort_unstable();
    assert_eq!(statuses, [201, 201, 201, 422, 422, 422, 422, 422]);
    let path = format!("/api/purchases/{}", purchase["id"]);
    let opened = owner.get_json(&path).await;
    assert_eq!(opened["lines"][0]["price_adjustments_cents"], 2700);
}
