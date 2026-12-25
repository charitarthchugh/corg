use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

/// A Warehouse Purchase of olive oil, paper towels and a rotisserie chicken.
fn groceries(membership: i64) -> Value {
    json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 3398 },
            { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "price_cents": 1999 },
            { "item_number": "5550001", "name": "Rotisserie Chicken", "quantity": 1, "price_cents": 499 },
        ],
        "tax_cents": 205,
        "total_cents": 6101,
    })
}

/// An installation with a signed-in Owner and one membership.
async fn household() -> (Installation, Visitor, i64) {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    (installation, owner, membership)
}

/// Records a purchase and returns it as Corg shows it when opened.
async fn record(person: &Visitor, purchase: &Value) -> Value {
    let response = person
        .post("/api/purchases")
        .json(purchase)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201, "{purchase}");
    let recorded: Value = response.json().await.unwrap();
    let opened = person
        .get_json(&format!("/api/purchases/{}", recorded["id"]))
        .await;
    assert_eq!(opened, recorded);
    opened
}

/// One amount of every line of a purchase, in order.
fn of_lines(purchase: &Value, amount: &str) -> Vec<i64> {
    let lines = purchase["lines"].as_array().unwrap();
    lines
        .iter()
        .map(|line| line[amount].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn a_line_discount_reduces_the_price_paid_of_only_that_line() {
    let (_installation, owner, membership) = household().await;
    let mut purchase = groceries(membership);
    purchase["lines"][0]["discount_cents"] = json!(600);
    purchase["total_cents"] = json!(5501);

    let recorded = record(&owner, &purchase).await;

    assert_eq!(of_lines(&recorded, "price_cents"), [3398, 1999, 499]);
    assert_eq!(of_lines(&recorded, "discount_cents"), [600, 0, 0]);
    assert_eq!(of_lines(&recorded, "price_paid_cents"), [2798, 1999, 499]);
}

/// A purchase whose lines have these prices and line discounts.
fn purchase_of(membership: i64, lines: &[(i64, i64)], order_discount_cents: i64) -> Value {
    let lines: Vec<Value> = lines
        .iter()
        .enumerate()
        .map(|(number, (price_cents, discount_cents))| {
            json!({
                "item_number": format!("900000{number}"),
                "name": format!("Product {number}"),
                "quantity": 1,
                "price_cents": price_cents,
                "discount_cents": discount_cents,
            })
        })
        .collect();
    json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": lines,
        "order_discount_cents": order_discount_cents,
        "tax_cents": 0,
        "total_cents": 0,
    })
}

#[tokio::test]
async fn an_order_wide_discount_is_shared_in_proportion_to_price_after_line_discounts() {
    let (_installation, owner, membership) = household().await;
    // After their own discounts the lines cost 30.00, 20.00 and 10.00.
    let purchase = purchase_of(membership, &[(3398, 398), (2000, 0), (1250, 250)], 600);

    let recorded = record(&owner, &purchase).await;

    assert_eq!(recorded["order_discount_cents"], 600);
    assert_eq!(of_lines(&recorded, "discount_cents"), [398, 0, 250]);
    assert_eq!(
        of_lines(&recorded, "order_discount_share_cents"),
        [300, 200, 100]
    );
    assert_eq!(of_lines(&recorded, "price_paid_cents"), [2700, 1800, 900]);
}

#[tokio::test]
async fn a_purchase_without_discounts_is_paid_for_at_its_prices() {
    let (_installation, owner, membership) = household().await;

    let recorded = record(&owner, &groceries(membership)).await;

    assert_eq!(recorded["order_discount_cents"], 0);
    assert_eq!(of_lines(&recorded, "discount_cents"), [0, 0, 0]);
    assert_eq!(of_lines(&recorded, "order_discount_share_cents"), [0, 0, 0]);
    assert_eq!(of_lines(&recorded, "price_paid_cents"), [3398, 1999, 499]);
}

/// Each share is rounded down, and the cents left over go one each to the
/// lines that lost the largest fraction of a cent, the earlier line first
/// when they lost the same. The expected shares were worked out by hand.
#[tokio::test]
async fn shares_of_an_order_wide_discount_equal_it_to_the_exact_cent() {
    let (_installation, owner, membership) = household().await;
    // (prices and line discounts, order-wide discount, shares, Price Paid)
    type Case = (&'static [(i64, i64)], i64, &'static [i64], &'static [i64]);
    let cases: [Case; 9] = [
        // 33.33 each: the cent left over goes to the first line.
        (
            &[(1000, 0), (1000, 0), (1000, 0)],
            100,
            &[34, 33, 33],
            &[966, 967, 967],
        ),
        // 66.67 each: two cents left over go to the first two lines.
        (
            &[(100, 0), (100, 0), (100, 0)],
            200,
            &[67, 67, 66],
            &[33, 33, 34],
        ),
        // 0.005, 0.005 and 4.99: the last line lost the most.
        (&[(1, 0), (1, 0), (998, 0)], 5, &[0, 0, 5], &[1, 1, 993]),
        // 4.995, 4.995 and 5.01: the first two lost the most.
        (
            &[(333, 0), (333, 0), (334, 0)],
            15,
            &[5, 5, 5],
            &[328, 328, 329],
        ),
        // 0.7, 0.2 and 0.1 of a single cent.
        (
            &[(700, 0), (200, 0), (100, 0)],
            1,
            &[1, 0, 0],
            &[699, 200, 100],
        ),
        // A line that cost nothing after its discount takes no share.
        (
            &[(800, 800), (500, 0), (500, 0)],
            101,
            &[0, 51, 50],
            &[0, 449, 450],
        ),
        // Line discounts change the proportions: 1.00, 2.00 and 4.00 share 0.10.
        (
            &[(900, 800), (200, 0), (450, 50)],
            10,
            &[1, 3, 6],
            &[99, 197, 394],
        ),
        // A discount of everything leaves nothing paid.
        (&[(100, 0), (250, 0)], 350, &[100, 250], &[0, 0]),
        // Too large for floating point: half of an odd number of cents each.
        (
            &[(9_007_199_254_740_993, 0), (9_007_199_254_740_993, 0)],
            9_007_199_254_740_993,
            &[4_503_599_627_370_497, 4_503_599_627_370_496],
            &[4_503_599_627_370_496, 4_503_599_627_370_497],
        ),
    ];

    for (lines, order_discount, shares, price_paid) in cases {
        let recorded = record(&owner, &purchase_of(membership, lines, order_discount)).await;

        assert_eq!(
            of_lines(&recorded, "order_discount_share_cents"),
            shares,
            "{lines:?} sharing {order_discount}"
        );
        assert_eq!(
            of_lines(&recorded, "price_paid_cents"),
            price_paid,
            "{lines:?} sharing {order_discount}"
        );
        assert_eq!(shares.iter().sum::<i64>(), order_discount);
    }
}

#[tokio::test]
async fn price_paid_excludes_tax() {
    let (_installation, owner, membership) = household().await;
    let mut purchase = purchase_of(membership, &[(3000, 500), (1000, 0)], 350);
    purchase["tax_cents"] = json!(0);
    purchase["total_cents"] = json!(3150);
    let untaxed = record(&owner, &purchase).await;
    purchase["tax_cents"] = json!(323);
    purchase["total_cents"] = json!(3473);

    let taxed = record(&owner, &purchase).await;

    assert_eq!(taxed["tax_cents"], 323);
    assert_eq!(of_lines(&taxed, "price_paid_cents"), [2250, 900]);
    assert_eq!(of_lines(&untaxed, "price_paid_cents"), [2250, 900]);
}

#[tokio::test]
async fn a_discount_larger_than_what_it_applies_to_is_refused_with_the_reason() {
    let (_installation, owner, membership) = household().await;
    let recorded = record(&owner, &groceries(membership)).await;
    let path = format!("/api/purchases/{}", recorded["id"]);
    let change = |pointer: &str, value: Value| {
        let mut purchase = groceries(membership);
        for (line, discount) in [0, 999, 0].into_iter().enumerate() {
            purchase["lines"][line]["discount_cents"] = json!(discount);
        }
        purchase["order_discount_cents"] = json!(0);
        *purchase.pointer_mut(pointer).unwrap() = value;
        purchase
    };
    // The lines cost 33.98, 19.99 less 9.99, and 4.99: 48.97 in all.
    let wrong = [
        (
            change("/lines/0/discount_cents", json!(3399)),
            "The discount on item number 1234567 cannot be more than its price of $33.98.",
        ),
        (
            change("/lines/1/discount_cents", json!(2000)),
            "The discount on item number 7654321 cannot be more than its price of $19.99.",
        ),
        (
            change("/lines/2/discount_cents", json!(-1)),
            "The discount on item number 5550001 cannot be less than zero.",
        ),
        (
            change("/order_discount_cents", json!(4898)),
            "The order-wide discount cannot be more than $48.97, the sum of the purchase lines after their own discounts.",
        ),
        (
            change("/order_discount_cents", json!(-1)),
            "The order-wide discount cannot be less than zero.",
        ),
    ];

    for (purchase, reason) in &wrong {
        for request in [owner.post("/api/purchases"), owner.put(&path)] {
            let response = request.json(purchase).send().await.unwrap();
            assert_eq!(response.status(), 422, "{purchase}");
            let refusal = response.text().await.unwrap();
            assert!(refusal.contains(reason), "{refusal} does not say: {reason}");
        }
    }

    let purchases = owner.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
    assert_eq!(owner.get_json(&path).await, recorded);
    // Discounts of exactly what they apply to are recorded.
    let mut free = change("/lines/0/discount_cents", json!(3398));
    free["order_discount_cents"] = json!(1499);
    let free = record(&owner, &free).await;
    assert_eq!(of_lines(&free, "price_paid_cents"), [0, 0, 0]);
}

#[tokio::test]
async fn correcting_a_line_or_a_discount_updates_price_paid() {
    let (_installation, owner, membership) = household().await;
    // After their own discounts the lines cost 30.00 and 10.00.
    let purchase = purchase_of(membership, &[(3500, 500), (1000, 0)], 400);
    let recorded = record(&owner, &purchase).await;
    assert_eq!(of_lines(&recorded, "price_paid_cents"), [2700, 900]);
    let path = format!("/api/purchases/{}", recorded["id"]);
    let correct = async |change: &dyn Fn(&mut Value)| {
        let mut correction = owner.get_json(&path).await;
        let mut lines = Vec::new();
        for line in correction["lines"].as_array().unwrap() {
            lines.push(json!({
                "id": line["id"],
                "item_number": line["product"]["item_number"],
                "quantity": line["quantity"],
                "price_cents": line["price_cents"],
                "discount_cents": line["discount_cents"],
            }));
        }
        correction["lines"] = json!(lines);
        correction["membership_id"] = json!(membership);
        change(&mut correction);
        let response = owner.put(&path).json(&correction).send().await.unwrap();
        assert_eq!(response.status(), 200);
        let corrected: Value = response.json().await.unwrap();
        assert_eq!(owner.get_json(&path).await, corrected);
        corrected
    };

    // The lines now cost 30.00 and 30.00 and share 4.00 equally.
    let corrected = correct(&|purchase| purchase["lines"][1]["price_cents"] = json!(3000)).await;
    assert_eq!(of_lines(&corrected, "price_paid_cents"), [2800, 2800]);

    // Without its discount the first line costs 35.00. Of the 4.00,
    // 400 x 3500 / 6500 = 215.38 and 400 x 3000 / 6500 = 184.62, and the
    // cent left over goes to the second line, which lost more.
    let corrected = correct(&|purchase| purchase["lines"][0]["discount_cents"] = json!(0)).await;
    assert_eq!(of_lines(&corrected, "discount_cents"), [0, 0]);
    assert_eq!(
        of_lines(&corrected, "order_discount_share_cents"),
        [215, 185]
    );
    assert_eq!(of_lines(&corrected, "price_paid_cents"), [3285, 2815]);

    let corrected = correct(&|purchase| purchase["order_discount_cents"] = json!(0)).await;
    assert_eq!(corrected["order_discount_cents"], 0);
    assert_eq!(of_lines(&corrected, "price_paid_cents"), [3500, 3000]);

    // Removing a line leaves the whole order-wide discount to the other.
    let corrected = correct(&|purchase| {
        purchase["order_discount_cents"] = json!(400);
        purchase["lines"].as_array_mut().unwrap().remove(0);
    })
    .await;
    assert_eq!(of_lines(&corrected, "order_discount_share_cents"), [400]);
    assert_eq!(of_lines(&corrected, "price_paid_cents"), [2600]);
}

/// An Online Order whose lines have the prices and discounts of `purchase_of`.
fn online_order_of(
    membership: i64,
    order_number: &str,
    lines: &[(i64, i64)],
    order_discount_cents: i64,
) -> Value {
    let mut order = purchase_of(membership, lines, order_discount_cents);
    order.as_object_mut().unwrap().remove("warehouse");
    order["order_number"] = json!(order_number);
    order["shipping_cents"] = json!(0);
    order["fees_cents"] = json!(0);
    order
}

/// Records an Online Order and returns it as Corg shows it when opened.
async fn record_online_order(person: &Visitor, order: &Value) -> Value {
    let response = person
        .post("/api/online-orders")
        .json(order)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201, "{order}");
    let recorded: Value = response.json().await.unwrap();
    let opened = person
        .get_json(&format!("/api/purchases/{}", recorded["id"]))
        .await;
    assert_eq!(opened, recorded);
    opened
}

#[tokio::test]
async fn the_price_paid_of_an_online_order_excludes_its_shipping_and_fees() {
    let (_installation, owner, membership) = household().await;
    // After their own discounts the lines cost 25.00 and 10.00, and share 3.50.
    let lines = [(3000, 500), (1000, 0)];
    let mut order = online_order_of(membership, "1122334455", &lines, 350);
    order["total_cents"] = json!(3150);
    let delivered_free = record_online_order(&owner, &order).await;
    order["order_number"] = json!("1122334456");
    order["shipping_cents"] = json!(599);
    order["fees_cents"] = json!(250);
    order["tax_cents"] = json!(323);
    order["total_cents"] = json!(4322);

    let shipped = record_online_order(&owner, &order).await;

    assert_eq!(shipped["shipping_cents"], 599);
    assert_eq!(shipped["fees_cents"], 250);
    assert_eq!(shipped["order_discount_cents"], 350);
    assert_eq!(of_lines(&shipped, "discount_cents"), [500, 0]);
    assert_eq!(of_lines(&shipped, "order_discount_share_cents"), [250, 100]);
    assert_eq!(of_lines(&shipped, "price_paid_cents"), [2250, 900]);
    assert_eq!(of_lines(&delivered_free, "price_paid_cents"), [2250, 900]);
}

#[tokio::test]
async fn a_discount_larger_than_what_it_applies_to_is_refused_on_an_online_order() {
    let (_installation, owner, membership) = household().await;
    let mut too_large_on_a_line = online_order_of(membership, "1122334455", &[(1000, 1001)], 0);
    too_large_on_a_line["shipping_cents"] = json!(599);
    let mut too_large_order_wide = online_order_of(membership, "1122334455", &[(1000, 200)], 801);
    too_large_order_wide["shipping_cents"] = json!(599);
    let wrong = [
        (
            too_large_on_a_line,
            "The discount on item number 9000000 cannot be more than its price of $10.00.",
        ),
        (
            too_large_order_wide,
            "The order-wide discount cannot be more than $8.00, the sum of the purchase lines after their own discounts.",
        ),
    ];

    for (order, reason) in &wrong {
        let response = owner
            .post("/api/online-orders")
            .json(order)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 422, "{order}");
        let refusal = response.text().await.unwrap();
        assert!(refusal.contains(reason), "{refusal} does not say: {reason}");
    }

    let purchases = owner.get_json("/api/purchases").await;
    assert!(purchases.as_array().unwrap().is_empty());
}

/// Sets the progress of a line of an Online Order and returns the order.
async fn set_progress(person: &Visitor, order: &Value, line: usize, progress: Value) -> Value {
    let path = format!(
        "/api/purchases/{}/lines/{}/progress",
        order["id"], order["lines"][line]["id"]
    );
    let response = person.put(&path).json(&progress).send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

/// An Online Order of a $60.00 vacuum bag set and four $10.00 towels, with
/// an order-wide discount.
fn bags_and_towels(membership: i64, order_discount_cents: i64) -> Value {
    json!({
        "order_number": "1122334455",
        "purchased_on": "2026-03-02",
        "membership_id": membership,
        "lines": [
            { "item_number": "4000123", "name": "Vacuum Bags", "quantity": 1, "price_cents": 6000 },
            { "item_number": "4000456", "name": "Bath Towel", "quantity": 4, "price_cents": 4000 },
        ],
        "order_discount_cents": order_discount_cents,
        "shipping_cents": 0,
        "fees_cents": 0,
        "tax_cents": 0,
        "total_cents": 10000 - order_discount_cents,
    })
}

#[tokio::test]
async fn a_cancelled_line_is_not_charged_and_takes_no_share_of_an_order_wide_discount() {
    let (_installation, owner, membership) = household().await;
    let order = record_online_order(&owner, &bags_and_towels(membership, 1000)).await;
    assert_eq!(of_lines(&order, "order_discount_share_cents"), [600, 400]);
    assert_eq!(of_lines(&order, "price_paid_cents"), [5400, 3600]);

    let order = set_progress(&owner, &order, 1, json!({ "cancelled": 4 })).await;

    // Only the vacuum bags were charged, so they take the whole discount:
    // 60.00 less 10.00 is the 50.00 that was paid.
    assert_eq!(of_lines(&order, "price_cents"), [6000, 4000]);
    assert_eq!(of_lines(&order, "order_discount_share_cents"), [1000, 0]);
    assert_eq!(of_lines(&order, "price_paid_cents"), [5000, 0]);
}

#[tokio::test]
async fn a_partly_cancelled_line_shares_a_discount_by_its_quantity_that_is_not_cancelled() {
    let (_installation, owner, membership) = household().await;
    let order = record_online_order(&owner, &bags_and_towels(membership, 900)).await;
    assert_eq!(of_lines(&order, "order_discount_share_cents"), [540, 360]);

    let progress = json!({ "delivered": 3, "cancelled": 1 });
    let order = set_progress(&owner, &order, 1, progress).await;

    // Three of the four towels were charged: 30.00 of the 40.00. The
    // discount of 9.00 is shared 60.00 to 30.00.
    assert_eq!(of_lines(&order, "order_discount_share_cents"), [600, 300]);
    assert_eq!(of_lines(&order, "price_paid_cents"), [5400, 2700]);
}

#[tokio::test]
async fn a_discount_never_takes_more_off_than_was_charged_once_lines_are_cancelled() {
    let (_installation, owner, membership) = household().await;
    let order = record_online_order(&owner, &bags_and_towels(membership, 7000)).await;

    let order = set_progress(&owner, &order, 0, json!({ "cancelled": 1 })).await;

    // Only the towels were charged, 40.00, which is less than the discount.
    assert_eq!(of_lines(&order, "order_discount_share_cents"), [0, 4000]);
    assert_eq!(of_lines(&order, "price_paid_cents"), [0, 0]);
}

#[tokio::test]
async fn the_product_shows_the_price_paid_of_each_of_its_purchase_lines() {
    let (_installation, owner, membership) = household().await;
    // After its own discount the olive oil costs 18.00 beside towels of
    // 10.00, and of the 3.00 off the purchase it takes 1.93.
    let mut purchase = purchase_of(membership, &[(2000, 200), (1000, 0)], 300);
    purchase["total_cents"] = json!(2500);
    let discounted = record(&owner, &purchase).await;
    let mut purchase = purchase_of(membership, &[(2000, 0)], 0);
    purchase["purchased_on"] = json!("2026-02-20");
    record(&owner, &purchase).await;

    let product = &discounted["lines"][0]["product"];
    let history = owner
        .get_json(&format!("/api/products/{}", product["id"]))
        .await;

    let lines = history["purchase_lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    // Newest first: the later purchase had no discount.
    assert_eq!(lines[0]["price_cents"], 2000);
    assert_eq!(lines[0]["price_paid_cents"], 2000);
    assert_eq!(lines[1]["price_cents"], 2000);
    assert_eq!(lines[1]["price_paid_cents"], 1607);
    assert_eq!(of_lines(&discounted, "price_paid_cents"), [1607, 893]);
}
