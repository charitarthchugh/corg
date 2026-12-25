//! The warehouses the form of a Warehouse Purchase offers.

use serde_json::{Value, json};

use crate::support::{Installation, Page, warehouse_purchase};

async fn record(
    owner: &crate::support::Visitor,
    membership: i64,
    on: &str,
    warehouse: &str,
) -> Value {
    let mut purchase = warehouse_purchase(membership, on, &[("11", "Eggs", 1)]);
    purchase["warehouse"] = json!(warehouse);
    let response = owner.post("/api/purchases").json(&purchase).send().await;
    response
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_costco_warehouses_are_listed_with_their_city_state_and_number() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let warehouses = owner.get_json("/api/warehouses").await;

    let costco = warehouses["costco"].as_array().unwrap();
    assert!(costco.len() > 600, "{} warehouses", costco.len());
    let numbered = |number: i64| costco.iter().find(|w| w["number"] == number).unwrap();
    assert_eq!(
        numbered(8),
        &json!({ "number": 8, "name": "Kirkland", "city": "Kirkland", "state": "WA", "label": "Kirkland, WA #8" })
    );
    // A warehouse named after something other than its city says both.
    assert_eq!(
        numbered(106)["label"],
        "Aurora Village (Shoreline, WA) #106"
    );
    // A name that only adds the state to the city is not said twice.
    assert_eq!(numbered(114)["label"], "Everett, WA #114");
    let labels: Vec<_> = costco
        .iter()
        .map(|w| w["label"].as_str().unwrap())
        .collect();
    let mut sorted = labels.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(labels, sorted, "in the order of their labels, each once");

    let signed_out = installation.visitor().get("/api/warehouses").send().await;
    assert_eq!(signed_out.unwrap().status(), 401);
}

#[tokio::test]
async fn the_warehouses_the_household_bought_in_come_first() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    assert_eq!(owner.get_json("/api/warehouses").await["used"], json!([]));

    record(&owner, membership, "2026-01-10", "Kirkland, WA #8").await;
    record(&owner, membership, "2026-01-20", "SYNTHVILLE #999").await;
    record(&owner, membership, "2026-02-01", "Kirkland, WA #8").await;
    let deleted = record(&owner, membership, "2026-03-01", "Tukwila, WA #6").await;
    let path = format!("/api/purchases/{}", deleted["id"]);
    owner
        .delete(&path)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // The newest first, each once, without what is in Trash.
    assert_eq!(
        owner.get_json("/api/warehouses").await["used"],
        json!(["Kirkland, WA #8", "SYNTHVILLE #999"])
    );

    let form = Page::open(&owner, "/purchases/new").await;
    assert_eq!(
        form.attributes("input[name=warehouse]", "list"),
        ["warehouses"]
    );
    let offered = form.values("datalist#warehouses option");
    assert_eq!(offered[..2], ["Kirkland, WA #8", "SYNTHVILLE #999"]);
    assert_eq!(
        offered.iter().filter(|w| *w == "Kirkland, WA #8").count(),
        1
    );
    assert!(offered.contains(&"Aurora Village (Shoreline, WA) #106".to_owned()));

    // An Online Order has no warehouse to choose.
    let online = Page::open(&owner, "/online-orders/new").await;
    assert_eq!(online.values("datalist#warehouses option"), [] as [&str; 0]);
}
