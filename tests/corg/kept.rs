use scraper::{Html, Selector};
use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

/// Records a purchase at `path` and returns it as Corg answered.
async fn record(person: &Visitor, path: &str, purchase: &Value) -> Value {
    let response = person.post(path).json(purchase).send().await.unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// A Warehouse Purchase of these `(item number, name, quantity)` lines.
fn warehouse_purchase(membership: i64, purchased_on: &str, lines: &[(&str, &str, i64)]) -> Value {
    json!({
        "purchased_on": purchased_on,
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": lines.iter().map(line).collect::<Vec<_>>(),
        "tax_cents": 0,
        "total_cents": 1000 * lines.len(),
    })
}

fn line((item_number, name, quantity): &(&str, &str, i64)) -> Value {
    json!({ "item_number": item_number, "name": name, "quantity": quantity, "price_cents": 1000 })
}

/// What is Kept, as `(product name, quantity Kept)`.
fn quantities(kept: &Value) -> Vec<(&str, i64)> {
    kept.as_array()
        .unwrap()
        .iter()
        .map(|kept| {
            (
                kept["product"]["name"].as_str().unwrap(),
                kept["kept_quantity"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn nothing_is_kept_before_anything_is_bought() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    assert_eq!(owner.get_json("/api/kept").await, json!([]));
}

#[tokio::test]
async fn nobody_sees_what_is_kept_without_signing_in() {
    let installation = Installation::with_owner().await;

    let response = installation
        .visitor()
        .get("/api/kept")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn warehouse_goods_are_kept_as_soon_as_they_are_purchased() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let first = record(
        &owner,
        "/api/purchases",
        &warehouse_purchase(
            membership,
            "2026-01-15",
            &[
                ("1234567", "Olive Oil 2 L", 2),
                ("7654321", "Paper Towels", 1),
            ],
        ),
    )
    .await;
    let second = record(
        &owner,
        "/api/purchases",
        &warehouse_purchase(membership, "2026-02-03", &[("1234567", "Olive Oil 2 L", 3)]),
    )
    .await;

    let kept = installation.member("Sam").await.get_json("/api/kept").await;

    assert_eq!(
        quantities(&kept),
        [("Olive Oil 2 L", 5), ("Paper Towels", 1)]
    );
    assert_eq!(kept[0]["product"], first["lines"][0]["product"]);
    // The purchase lines behind the quantity, newest purchase first.
    assert_eq!(
        kept[0]["purchase_lines"],
        json!([
            {
                "id": second["lines"][0]["id"],
                "purchase": { "id": second["id"], "purchased_on": "2026-02-03", "warehouse": "Seattle" },
                "quantity": 3,
                "kept_quantity": 3,
            },
            {
                "id": first["lines"][0]["id"],
                "purchase": { "id": first["id"], "purchased_on": "2026-01-15", "warehouse": "Seattle" },
                "quantity": 2,
                "kept_quantity": 2,
            },
        ])
    );
    assert_eq!(kept[1]["purchase_lines"].as_array().unwrap().len(), 1);
    assert_eq!(kept[1]["purchase_lines"][0]["id"], first["lines"][1]["id"]);
}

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
async fn online_goods_are_kept_only_once_delivered() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, "/api/online-orders", &vacuum_and_towels(membership)).await;
    assert_eq!(owner.get_json("/api/kept").await, json!([]));

    progress(&owner, &order, 0, json!({ "shipped": 1 })).await;
    assert_eq!(owner.get_json("/api/kept").await, json!([]));

    // Two of the three packs of towels arrive in a first box.
    progress(&owner, &order, 1, json!({ "shipped": 1, "delivered": 2 })).await;
    let kept = owner.get_json("/api/kept").await;
    assert_eq!(quantities(&kept), [("Bath Towels 6-pack", 2)]);
    assert_eq!(
        kept[0]["purchase_lines"],
        json!([{
            "id": order["lines"][1]["id"],
            "purchase": { "id": order["id"], "purchased_on": "2026-03-02", "order_number": "1122334455" },
            "quantity": 3,
            "kept_quantity": 2,
        }])
    );

    progress(&owner, &order, 0, json!({ "delivered": 1 })).await;
    progress(&owner, &order, 1, json!({ "delivered": 3 })).await;
    let kept = owner.get_json("/api/kept").await;
    assert_eq!(
        quantities(&kept),
        [("Bath Towels 6-pack", 3), ("Robot Vacuum", 1)]
    );
}

#[tokio::test]
async fn a_cancelled_line_is_never_kept() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, "/api/online-orders", &vacuum_and_towels(membership)).await;

    progress(&owner, &order, 0, json!({ "cancelled": 1 })).await;
    // One pack of towels is called off and the other two arrive.
    progress(&owner, &order, 1, json!({ "cancelled": 1, "delivered": 2 })).await;

    let kept = owner.get_json("/api/kept").await;
    assert_eq!(quantities(&kept), [("Bath Towels 6-pack", 2)]);
    assert_eq!(kept[0]["purchase_lines"][0]["quantity"], 3);
    assert_eq!(kept[0]["purchase_lines"][0]["kept_quantity"], 2);
}

/// Changes a product.
async fn change_product(person: &Visitor, product: &Value, changes: Value) {
    let path = format!("/api/products/{}", product["id"]);
    let response = person.patch(&path).json(&changes).send().await.unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn a_service_is_never_kept() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = record(
        &owner,
        "/api/purchases",
        &warehouse_purchase(
            membership,
            "2026-01-15",
            &[("1234567", "Olive Oil 2 L", 2), ("9000001", "Car Wash", 1)],
        ),
    )
    .await;
    let mut order = vacuum_and_towels(membership);
    order["lines"][0] = json!(
        { "item_number": "9000002", "name": "Membership Fee", "quantity": 1, "price_cents": 6500 }
    );
    let order = record(&owner, "/api/online-orders", &order).await;
    progress(&owner, &order, 0, json!({ "delivered": 1 })).await;
    let car_wash = &purchase["lines"][1]["product"];
    let fee = &order["lines"][0]["product"];

    change_product(&owner, car_wash, json!({ "is_service": true })).await;
    change_product(&owner, fee, json!({ "is_service": true })).await;

    let kept = owner.get_json("/api/kept").await;
    assert_eq!(quantities(&kept), [("Olive Oil 2 L", 2)]);

    // Marked as a service by mistake: its goods are Kept again.
    change_product(&owner, car_wash, json!({ "is_service": false })).await;
    let kept = owner.get_json("/api/kept").await;
    assert_eq!(quantities(&kept), [("Car Wash", 1), ("Olive Oil 2 L", 2)]);
}

#[tokio::test]
async fn correcting_a_purchase_changes_what_is_kept_straight_away() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = record(
        &owner,
        "/api/purchases",
        &warehouse_purchase(
            membership,
            "2026-01-15",
            &[
                ("1234567", "Olive Oil 2 L", 2),
                ("7654321", "Paper Towels", 1),
            ],
        ),
    )
    .await;

    // There were four bottles of oil, no paper towels, and a bag of rice.
    let mut correction = warehouse_purchase(
        membership,
        "2026-01-15",
        &[
            ("1234567", "Olive Oil 2 L", 4),
            ("5550001", "Rice 10 kg", 1),
        ],
    );
    correction["lines"][0]["id"] = purchase["lines"][0]["id"].clone();
    let path = format!("/api/purchases/{}", purchase["id"]);
    let response = owner.put(&path).json(&correction).send().await.unwrap();
    assert_eq!(response.status(), 200);

    let kept = owner.get_json("/api/kept").await;
    assert_eq!(quantities(&kept), [("Olive Oil 2 L", 4), ("Rice 10 kg", 1)]);
    assert_eq!(
        kept[0]["purchase_lines"][0]["id"],
        purchase["lines"][0]["id"]
    );
    assert_eq!(kept[0]["purchase_lines"][0]["kept_quantity"], 4);
}

#[tokio::test]
async fn correcting_progress_changes_what_is_kept_straight_away() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = record(&owner, "/api/online-orders", &vacuum_and_towels(membership)).await;
    progress(&owner, &order, 0, json!({ "delivered": 1 })).await;
    progress(&owner, &order, 1, json!({ "delivered": 3 })).await;
    let kept = owner.get_json("/api/kept").await;
    assert_eq!(
        quantities(&kept),
        [("Bath Towels 6-pack", 3), ("Robot Vacuum", 1)]
    );

    // The vacuum was marked Delivered by mistake, and one pack of towels too.
    progress(&owner, &order, 0, json!({ "shipped": 1 })).await;
    progress(&owner, &order, 1, json!({ "ordered": 1, "delivered": 2 })).await;

    let kept = owner.get_json("/api/kept").await;
    assert_eq!(quantities(&kept), [("Bath Towels 6-pack", 2)]);
}

/// The text of each element of the page at `path` that `selector` finds,
/// with single spaces, and where each of them links to.
async fn shown(person: &Visitor, path: &str, selector: &str) -> (Vec<String>, Vec<String>) {
    let response = person.get(path).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.url().path(), path);
    let page = Html::parse_document(&response.text().await.unwrap());
    let selector = Selector::parse(selector).unwrap();
    let link = Selector::parse("a").unwrap();
    let texts = page.select(&selector).map(|element| {
        let text: String = element.text().collect();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    });
    let links = page.select(&selector).flat_map(|element| {
        let links = element.select(&link);
        links.map(|link| link.attr("href").unwrap_or_default().to_owned())
    });
    (texts.collect(), links.collect())
}

/// A smoke test of the page. The rules behind it are tested above.
#[tokio::test]
async fn the_kept_page_lists_products_with_the_purchase_lines_behind_them() {
    let installation = Installation::with_owner().await;
    let response = installation.visitor().get("/kept").send().await.unwrap();
    assert_eq!(response.url().path(), "/sign-in");
    let owner = installation.owner().await;
    let (_, home_links) = shown(&owner, "/", "main").await;
    assert!(home_links.contains(&"/kept".to_owned()), "{home_links:?}");
    let (nothing, _) = shown(&owner, "/kept", "main p").await;
    assert_eq!(nothing, ["Nothing is Kept yet."]);

    let membership = owner.add_membership("Gold Star").await;
    let purchase = record(
        &owner,
        "/api/purchases",
        &warehouse_purchase(
            membership,
            "2026-03-05",
            &[
                ("4000456", "Bath Towels 6-pack", 1),
                ("1234567", "Olive Oil 2 L", 2),
            ],
        ),
    )
    .await;
    let order = record(&owner, "/api/online-orders", &vacuum_and_towels(membership)).await;
    progress(&owner, &order, 1, json!({ "ordered": 1, "delivered": 2 })).await;

    let (products, product_links) = shown(&owner, "/kept", "main h2").await;
    assert_eq!(
        products,
        ["Bath Towels 6-pack: 3 Kept", "Olive Oil 2 L: 2 Kept"]
    );
    let towels = &purchase["lines"][0]["product"]["id"];
    let oil = &purchase["lines"][1]["product"]["id"];
    assert_eq!(
        product_links,
        [format!("/products/{towels}"), format!("/products/{oil}")]
    );
    let (lines, purchase_links) = shown(&owner, "/kept", "main tbody tr").await;
    assert_eq!(
        lines,
        [
            "2026-03-05 Seattle 1 1",
            "2026-03-02 Online Order 1122334455 3 2",
            "2026-03-05 Seattle 2 2",
        ]
    );
    let (purchase, order) = (&purchase["id"], &order["id"]);
    assert_eq!(
        purchase_links,
        [
            format!("/purchases/{purchase}"),
            format!("/purchases/{order}"),
            format!("/purchases/{purchase}"),
        ]
    );
}
