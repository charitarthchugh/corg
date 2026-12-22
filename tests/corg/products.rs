use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

/// Records a Warehouse Purchase of these `(item number, name as printed)`
/// lines and returns it as Corg answered.
async fn buy(person: &Visitor, purchased_on: &str, lines: &[(&str, &str)]) -> Value {
    let membership = match person.get_json("/api/memberships").await[0]["id"].as_i64() {
        Some(membership) => membership,
        None => person.add_membership("Gold Star").await,
    };
    let lines: Vec<Value> = lines
        .iter()
        .map(|(item_number, name)| {
            json!({ "item_number": item_number, "name": name, "quantity": 1, "price_cents": 1000 })
        })
        .collect();
    let response = person
        .post("/api/purchases")
        .json(&json!({
            "purchased_on": purchased_on,
            "warehouse": "Seattle",
            "membership_id": membership,
            "tax_cents": 0,
            "total_cents": 1000 * lines.len(),
            "lines": lines,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// Changes a product and returns it as Corg answered.
async fn change(person: &Visitor, product: &Value, changes: Value) -> Value {
    let response = person
        .patch(&format!("/api/products/{}", product["id"]))
        .json(&changes)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

#[tokio::test]
async fn a_corrected_product_name_applies_everywhere_and_the_receipt_text_is_kept() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let first = buy(&owner, "2026-01-15", &[("1234567", "KS EVOO 2L")]).await;
    let second = buy(&owner, "2026-02-03", &[("1234567", "KS EVOO 2L")]).await;
    let product = &first["lines"][0]["product"];
    assert_eq!(product["name"], "KS EVOO 2L");
    assert_eq!(product["receipt_name"], "KS EVOO 2L");

    let changed = change(&owner, product, json!({ "name": " Olive Oil 2 L " })).await;

    assert_eq!(changed["name"], "Olive Oil 2 L");
    assert_eq!(changed["receipt_name"], "KS EVOO 2L");
    let member = installation.member("Sam").await;
    for purchase in [&first, &second] {
        let opened = member
            .get_json(&format!("/api/purchases/{}", purchase["id"]))
            .await;
        assert_eq!(opened["lines"][0]["product"]["name"], "Olive Oil 2 L");
        assert_eq!(opened["lines"][0]["product"]["receipt_name"], "KS EVOO 2L");
    }
    let history = member
        .get_json(&format!("/api/products/{}", product["id"]))
        .await;
    assert_eq!(history, changed);
    assert_eq!(history["purchase_lines"].as_array().unwrap().len(), 2);
}

/// Adds a category and returns its id.
async fn add_category(person: &Visitor, name: &str) -> i64 {
    let response = person
        .post("/api/categories")
        .json(&json!({ "name": name }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json::<Value>().await.unwrap()["id"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn categories_can_be_added_and_renamed() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    assert_eq!(member.get_json("/api/categories").await, json!([]));

    let food = add_category(&member, " Food ").await;
    let electronics = add_category(&member, "Electronics").await;
    let renamed = member
        .patch(&format!("/api/categories/{electronics}"))
        .json(&json!({ "name": "Appliances" }))
        .send()
        .await
        .unwrap();

    assert_eq!(renamed.status(), 200);
    assert_eq!(
        renamed.json::<Value>().await.unwrap(),
        json!({ "id": electronics, "name": "Appliances" })
    );
    assert_eq!(
        installation.owner().await.get_json("/api/categories").await,
        json!([
            { "id": electronics, "name": "Appliances" },
            { "id": food, "name": "Food" },
        ])
    );
}

#[tokio::test]
async fn a_category_needs_a_name_no_other_category_has() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let food = add_category(&owner, "Food").await;
    let household = add_category(&owner, "Household").await;

    let unnamed = owner.post("/api/categories").json(&json!({ "name": " " }));
    let unnamed = unnamed.send().await.unwrap();
    assert_eq!(unnamed.status(), 422);
    assert_eq!(
        unnamed.json::<Value>().await.unwrap()["error"],
        "Enter a name for the category."
    );
    let again = owner
        .post("/api/categories")
        .json(&json!({ "name": "Food" }));
    let again = again.send().await.unwrap();
    assert_eq!(again.status(), 422);
    assert_eq!(
        again.json::<Value>().await.unwrap()["error"],
        "There is already a category called Food."
    );
    let taken = owner
        .patch(&format!("/api/categories/{household}"))
        .json(&json!({ "name": "Food" }));
    assert_eq!(taken.send().await.unwrap().status(), 422);
    let same = owner
        .patch(&format!("/api/categories/{food}"))
        .json(&json!({ "name": "Food" }));
    assert_eq!(same.send().await.unwrap().status(), 200);
    let missing = owner
        .patch(&format!("/api/categories/{}", household + 1))
        .json(&json!({ "name": "Garden" }));
    assert_eq!(missing.send().await.unwrap().status(), 404);

    assert_eq!(
        owner.get_json("/api/categories").await,
        json!([{ "id": food, "name": "Food" }, { "id": household, "name": "Household" }])
    );
}

#[tokio::test]
async fn a_product_has_at_most_one_category_and_changing_it_applies_to_all_its_purchase_lines() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let lines = [("1234567", "Olive Oil 2 L"), ("7654321", "Paper Towels")];
    let first = buy(&owner, "2026-01-15", &lines).await;
    let second = buy(&owner, "2026-02-03", &lines[..1]).await;
    let olive_oil = &first["lines"][0]["product"];
    assert_eq!(olive_oil["category"], Value::Null);
    let food = add_category(&owner, "Food").await;
    let pantry = add_category(&owner, "Pantry").await;

    let changed = change(&owner, olive_oil, json!({ "category_id": food })).await;
    assert_eq!(changed["category"], json!({ "id": food, "name": "Food" }));
    let changed = change(&owner, olive_oil, json!({ "category_id": pantry })).await;

    let category = json!({ "id": pantry, "name": "Pantry" });
    assert_eq!(changed["category"], category);
    assert_eq!(changed["name"], "Olive Oil 2 L");
    let first = owner
        .get_json(&format!("/api/purchases/{}", first["id"]))
        .await;
    let second = owner
        .get_json(&format!("/api/purchases/{}", second["id"]))
        .await;
    assert_eq!(first["lines"][0]["product"]["category"], category);
    assert_eq!(second["lines"][0]["product"]["category"], category);
    assert_eq!(first["lines"][1]["product"]["category"], Value::Null);

    // Renaming the category reaches the same purchase lines.
    let renamed = owner
        .patch(&format!("/api/categories/{pantry}"))
        .json(&json!({ "name": "Groceries" }));
    assert_eq!(renamed.send().await.unwrap().status(), 200);
    let second = owner
        .get_json(&format!("/api/purchases/{}", second["id"]))
        .await;
    assert_eq!(
        second["lines"][0]["product"]["category"],
        json!({ "id": pantry, "name": "Groceries" })
    );

    // A change that does not mention the category leaves it alone.
    let changed = change(&owner, olive_oil, json!({ "name": "Olive Oil" })).await;
    assert_eq!(changed["category"]["name"], "Groceries");
    let changed = change(&owner, olive_oil, json!({ "category_id": null })).await;
    assert_eq!(changed["category"], Value::Null);
    assert_eq!(changed["name"], "Olive Oil");
}

#[tokio::test]
async fn a_change_to_a_product_that_makes_no_sense_is_refused_with_the_reason() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = buy(&owner, "2026-01-15", &[("1234567", "Olive Oil 2 L")]).await;
    let product = &purchase["lines"][0]["product"];
    let food = add_category(&owner, "Food").await;
    change(&owner, product, json!({ "category_id": food })).await;
    let path = format!("/api/products/{}", product["id"]);

    for (changes, reason) in [
        (json!({ "name": " " }), "Enter a name for the product."),
        (
            json!({ "name": "Oil", "category_id": food + 1 }),
            "Choose one of the household's categories.",
        ),
    ] {
        let refused = owner.patch(&path).json(&changes).send().await.unwrap();
        assert_eq!(refused.status(), 422);
        assert_eq!(refused.json::<Value>().await.unwrap()["error"], reason);
    }

    let unchanged = owner.get_json(&path).await;
    assert_eq!(unchanged["name"], "Olive Oil 2 L");
    assert_eq!(unchanged["category"]["id"], food);
    let missing = owner
        .patch(&format!(
            "/api/products/{}",
            product["id"].as_i64().unwrap() + 1
        ))
        .json(&json!({ "name": "Oil" }));
    assert_eq!(missing.send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn a_product_can_be_marked_as_a_service_and_its_purchase_lines_show_this() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let lines = [("9000001", "Regular Gas"), ("7654321", "Paper Towels")];
    let first = buy(&owner, "2026-01-15", &lines).await;
    let second = buy(&owner, "2026-02-03", &lines[..1]).await;
    let fuel = &first["lines"][0]["product"];
    assert_eq!(fuel["is_service"], false);

    let changed = change(&owner, fuel, json!({ "is_service": true })).await;

    assert_eq!(changed["is_service"], true);
    let first = owner
        .get_json(&format!("/api/purchases/{}", first["id"]))
        .await;
    let second = owner
        .get_json(&format!("/api/purchases/{}", second["id"]))
        .await;
    assert_eq!(first["lines"][0]["product"]["is_service"], true);
    assert_eq!(second["lines"][0]["product"]["is_service"], true);
    assert_eq!(first["lines"][1]["product"]["is_service"], false);

    // A change that does not mention it leaves the product a service.
    let changed = change(&owner, fuel, json!({ "name": "Fuel" })).await;
    assert_eq!(changed["is_service"], true);
    let changed = change(&owner, fuel, json!({ "is_service": false })).await;
    assert_eq!(changed["is_service"], false);
    assert_eq!(changed["name"], "Fuel");
}

#[tokio::test]
async fn categories_and_changes_to_products_are_refused_to_people_who_are_not_signed_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = buy(&owner, "2026-01-15", &[("1234567", "Olive Oil 2 L")]).await;
    let product = &purchase["lines"][0]["product"];
    let food = add_category(&owner, "Food").await;
    let visitor = installation.visitor();
    let name = json!({ "name": "Changed" });

    for request in [
        visitor.get("/api/categories"),
        visitor.post("/api/categories").json(&name),
        visitor
            .patch(&format!("/api/categories/{food}"))
            .json(&name),
        visitor
            .patch(&format!("/api/products/{}", product["id"]))
            .json(&name),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 401);
    }

    assert_eq!(
        owner.get_json("/api/categories").await,
        json!([{ "id": food, "name": "Food" }])
    );
    let product = owner
        .get_json(&format!("/api/products/{}", product["id"]))
        .await;
    assert_eq!(product["name"], "Olive Oil 2 L");
}
