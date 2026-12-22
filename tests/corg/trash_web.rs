//! A smoke test of deleting and restoring in the pages. The rules behind
//! them are tested through the API.

use reqwest::multipart::{Form, Part};
use scraper::{Html, Selector};
use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

/// What a person sees in their browser.
struct Page {
    status: u16,
    path: String,
    html: Html,
}

impl Page {
    async fn open(visitor: &Visitor, path: &str) -> Self {
        Self::read(visitor.get(path).send().await.unwrap()).await
    }

    /// Fills in the page's form that goes to `action` and sends it.
    async fn submit(&self, visitor: &Visitor, action: &str, fields: &[(&str, &str)]) -> Self {
        let form = Selector::parse(&format!("form[method=post][action='{action}']")).unwrap();
        let form = self.html.select(&form).next().expect("no form");
        for (name, _) in fields {
            let field = Selector::parse(&format!("[name={name}]")).unwrap();
            assert!(form.select(&field).next().is_some(), "no field {name}");
        }
        Self::read(visitor.post(action).form(fields).send().await.unwrap()).await
    }

    async fn read(response: reqwest::Response) -> Self {
        Self {
            status: response.status().as_u16(),
            path: response.url().path().to_owned(),
            html: Html::parse_document(&response.text().await.unwrap()),
        }
    }

    /// The text of each element that `selector` finds, with single spaces.
    fn texts(&self, selector: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| {
                let text: String = element.text().collect();
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .collect()
    }
}

async fn post(person: &Visitor, path: &str, body: &Value) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

#[tokio::test]
async fn a_purchase_and_a_return_can_be_deleted_and_restored_in_the_pages() {
    let installation = Installation::with_owner().await;
    let page = Page::open(&installation.visitor(), "/trash").await;
    assert_eq!(page.path, "/sign-in");
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 1000 }],
        "tax_cents": 0,
        "total_cents": 1000,
    });
    let purchase = post(&owner, "/api/purchases", &purchase).await;
    let a_return = json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "quantity": 1, "refund_cents": 500 }],
        "refund_total_cents": 500,
    });
    let a_return = post(&owner, "/api/returns", &a_return).await;
    let match_path = format!(
        "/api/returns/{}/lines/{}/match",
        a_return["id"], a_return["lines"][0]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase["lines"][0]["id"] });
    let matched = owner.put(&match_path).json(&chosen).send().await.unwrap();
    assert_eq!(matched.status(), 200);
    let purchase_path = format!("/purchases/{}", purchase["id"]);
    let return_path = format!("/returns/{}", a_return["id"]);
    let delete_purchase = format!("{purchase_path}/delete");

    let empty = Page::open(&owner, "/trash").await;
    assert_eq!(empty.texts("main p"), ["Trash is empty."]);

    // Deleting a purchase with a confirmed match warns first.
    let page = Page::open(&owner, &purchase_path).await;
    let warning = page.submit(&owner, &delete_purchase, &[]).await;
    assert_eq!(warning.status, 409);
    assert_eq!(
        warning.texts(".error"),
        [
            "1 return line has a confirmed match to this purchase. Deleting the purchase makes it Unmatched."
        ]
    );
    let trash = warning
        .submit(&owner, &delete_purchase, &[("unmatch", "true")])
        .await;
    assert_eq!(trash.path, "/trash");
    assert_eq!(
        trash.texts("#purchases tbody tr td"),
        [
            "2026-01-15",
            "Seattle",
            "$10.00",
            "2026-01-31 12:00 UTC",
            "Restore"
        ]
    );
    assert_eq!(Page::open(&owner, &purchase_path).await.status, 404);
    let unmatched = Page::open(&owner, &return_path).await;
    assert!(
        unmatched
            .texts("tbody td")
            .contains(&"Unmatched".to_owned())
    );

    // Restoring brings the purchase back with its match.
    let restore = format!("/trash{purchase_path}/restore");
    let restored = trash.submit(&owner, &restore, &[]).await;
    assert_eq!(restored.path, purchase_path);
    assert_eq!(restored.status, 200);
    let rematched = Page::open(&owner, &return_path).await;
    assert!(
        !rematched
            .texts("tbody td")
            .contains(&"Unmatched".to_owned())
    );

    // A return goes to Trash from its page, and comes back from there.
    let trash = rematched
        .submit(&owner, &format!("{return_path}/delete"), &[])
        .await;
    assert_eq!(trash.path, "/trash");
    assert_eq!(
        trash.texts("#returns tbody tr td"),
        [
            "2026-02-01",
            "Gold Star",
            "$5.00",
            "2026-01-31 12:00 UTC",
            "Restore"
        ]
    );
    assert_eq!(Page::open(&owner, &return_path).await.status, 404);
    let restore = format!("/trash{return_path}/restore");
    let restored = trash.submit(&owner, &restore, &[]).await;
    assert_eq!(restored.path, return_path);
    assert_eq!(restored.status, 200);
}

#[tokio::test]
async fn the_pages_tell_which_matches_did_not_come_back_and_offer_to_restore_on_import() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "price_cents": 1000 }],
        "tax_cents": 0,
        "total_cents": 1000,
    });
    let purchase = post(&owner, "/api/purchases", &purchase).await;
    let chosen = json!({ "purchase_line_id": purchase["lines"][0]["id"] });
    let mut returns = Vec::new();
    for returned_on in ["2026-02-01", "2026-02-03"] {
        let a_return = json!({
            "returned_on": returned_on,
            "membership_id": membership,
            "lines": [{ "item_number": "1234567", "quantity": 1, "refund_cents": 500 }],
            "refund_total_cents": 500,
        });
        let a_return = post(&owner, "/api/returns", &a_return).await;
        let match_path = format!(
            "/api/returns/{}/lines/{}/match",
            a_return["id"], a_return["lines"][0]["id"]
        );
        let matched = owner.put(&match_path).json(&chosen).send().await.unwrap();
        assert_eq!(matched.status(), 200);
        // In Trash, so that the next return can take the same goods.
        let path = format!("/api/returns/{}", a_return["id"]);
        assert_eq!(owner.delete(&path).send().await.unwrap().status(), 200);
        returns.push(a_return);
    }
    let trash = Page::open(&owner, "/trash").await;
    let restore = format!("/trash/returns/{}/restore", returns[1]["id"]);
    assert_eq!(trash.submit(&owner, &restore, &[]).await.status, 200);

    // The first return's goods are on the second return now.
    let restore = format!("/trash/returns/{}/restore", returns[0]["id"]);
    let told = trash.submit(&owner, &restore, &[]).await;

    assert_eq!(told.status, 200);
    assert_eq!(told.path, restore);
    assert_eq!(
        told.texts(".not-restored li"),
        [
            "Olive Oil 2 L, quantity 1: The return line is for 1, but only 0 can still be returned on the purchase line it was matched to."
        ]
    );

    // An Online Order in Trash can be restored from the form that refuses it.
    let order = json!({
        "order_number": "1122334455",
        "purchased_on": "2026-03-02",
        "membership_id": membership,
        "lines": [{ "item_number": "4000123", "name": "Robot Vacuum", "quantity": 1, "price_cents": 29999 }],
        "shipping_cents": 0,
        "fees_cents": 0,
        "tax_cents": 0,
        "total_cents": 29999,
    });
    let order = post(&owner, "/api/online-orders", &order).await;
    let order_path = format!("/api/purchases/{}", order["id"]);
    assert_eq!(
        owner.delete(&order_path).send().await.unwrap().status(),
        200
    );
    let form = Page::open(&owner, "/online-orders/new").await;
    let membership = membership.to_string();
    let refused = form
        .submit(
            &owner,
            "/online-orders",
            &[
                ("order_number", "1122334455"),
                ("purchased_on", "2026-03-02"),
                ("membership_id", &membership),
                ("line_id", ""),
                ("item_number", "4000123"),
                ("product_name", "Robot Vacuum"),
                ("quantity", "1"),
                ("price", "299.99"),
                ("total", "299.99"),
            ],
        )
        .await;
    assert_eq!(refused.status, 409);
    let restore = format!("/trash/purchases/{}/restore", order["id"]);
    let restored = refused.submit(&owner, &restore, &[]).await;
    assert_eq!(restored.path, format!("/purchases/{}", order["id"]));

    // So can the purchase of a receipt that is imported again.
    let import = || async {
        let receipt = std::fs::read("tests/samples/costco/warehouse_receipt.pdf").unwrap();
        let form = Form::new()
            .text("membership_id", membership.clone())
            .part("file", Part::bytes(receipt).file_name("receipt.pdf"));
        Page::read(owner.post("/import").multipart(form).send().await.unwrap()).await
    };
    let imported = import().await;
    assert!(
        imported.path.starts_with("/purchases/"),
        "{}",
        imported.path
    );
    let deleted = owner.delete(&format!("/api{}", imported.path));
    assert_eq!(deleted.send().await.unwrap().status(), 200);
    let offer = import().await;
    assert_eq!((offer.status, offer.path.as_str()), (200, "/import"));
    assert_eq!(
        offer.texts(".in-trash p"),
        ["This purchase is in Trash. Nothing was imported."]
    );
    let restore = format!("/trash{}/restore", imported.path);
    let restored = offer.submit(&owner, &restore, &[]).await;
    assert_eq!(restored.path, imported.path);

    // And the return of a return receipt that is imported again.
    let import = || async {
        let receipt = std::fs::read("tests/samples/costco/warehouse_return_receipt.pdf").unwrap();
        let form = Form::new()
            .text("membership_id", membership.clone())
            .part("file", Part::bytes(receipt).file_name("return.pdf"));
        Page::read(owner.post("/import").multipart(form).send().await.unwrap()).await
    };
    let imported = import().await;
    assert!(imported.path.starts_with("/returns/"), "{}", imported.path);
    let deleted = owner.delete(&format!("/api{}", imported.path));
    assert_eq!(deleted.send().await.unwrap().status(), 200);
    let offer = import().await;
    assert_eq!((offer.status, offer.path.as_str()), (200, "/import"));
    assert_eq!(
        offer.texts(".in-trash p"),
        ["This return is in Trash. Nothing was imported."]
    );
    let restore = format!("/trash{}/restore", imported.path);
    let restored = offer.submit(&owner, &restore, &[]).await;
    assert_eq!(restored.path, imported.path);
}
