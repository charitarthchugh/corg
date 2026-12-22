//! A smoke test of recording a Warehouse Purchase in the pages. The rules
//! behind them are tested through the API.

use reqwest::{
    Response,
    multipart::{Form, Part},
};
use scraper::{Html, Selector};

use serde_json::{Value, json};

use crate::support::{Installation, Visitor};

#[tokio::test]
async fn a_warehouse_purchase_can_be_recorded_browsed_and_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let page = Page::open(&owner, "/memberships").await;
    let page = page
        .submit(&owner, "/memberships", &[("name", "Gold Star")])
        .await;
    assert_eq!((page.status, page.path.as_str()), (200, "/memberships"));
    assert_eq!(page.values("input[name=name]"), ["Gold Star", ""]);

    let page = Page::open(&owner, "/purchases/new").await;
    assert_eq!(
        page.texts("select[name=membership_id] option"),
        ["Gold Star"]
    );
    let membership = page.values("select[name=membership_id] option")[0].clone();
    let fields = [
        ("purchased_on", "2026-01-15"),
        ("warehouse", "Seattle"),
        ("membership_id", membership.as_str()),
        ("line_id", ""),
        ("item_number", "1234567"),
        ("product_name", "Olive Oil 2 L"),
        ("quantity", "2"),
        ("price", "33.98"),
        ("discount", "4.00"),
        ("line_id", ""),
        ("item_number", ""),
        ("product_name", ""),
        ("quantity", ""),
        ("price", ""),
        ("discount", ""),
        ("line_id", ""),
        ("item_number", "7654321"),
        ("product_name", "Paper Towels"),
        ("quantity", ""),
        ("price", "$1,019.9"),
        ("discount", ""),
        ("order_discount", "10"),
        ("tax", "2.05"),
        ("total", "1055.93"),
    ];

    let refused = page
        .submit(
            &owner,
            "/purchases",
            &[&fields[..7], &[("price", "33.985")], &fields[8..]].concat(),
        )
        .await;
    assert_eq!(refused.status, 422);
    assert!(
        refused
            .text()
            .contains("Enter the price of item number 1234567 in dollars and cents")
    );
    assert_eq!(refused.values("input[name=warehouse]"), ["Seattle"]);
    assert_eq!(
        refused.values("input[name=product_name]")[..3],
        ["Olive Oil 2 L", "", "Paper Towels"]
    );

    // A discount larger than its line is refused too, by the same rule as in the API.
    let refused = refused
        .submit(
            &owner,
            "/purchases",
            &[&fields[..8], &[("discount", "33.99")], &fields[9..]].concat(),
        )
        .await;
    assert_eq!(refused.status, 422);
    assert!(
        refused.text().contains(
            "The discount on item number 1234567 cannot be more than its price of $33.98."
        )
    );
    assert_eq!(refused.values("input[name=discount]")[0], "33.99");
    assert_eq!(refused.values("input[name=order_discount]"), ["10"]);

    let purchase = refused.submit(&owner, "/purchases", &fields).await;
    assert_eq!(purchase.status, 200);
    assert!(
        purchase.path.starts_with("/purchases/"),
        "{}",
        purchase.path
    );
    assert_eq!(
        purchase.texts("tbody tr"),
        // The lines cost 29.98 and 1019.90 after their own discounts, so
        // their shares of the 10.00 are 0.2856 and 9.7144: 0.29 and 9.71.
        [
            "1234567 Olive Oil 2 L 2 $33.98 $4.00 $29.69",
            "7654321 Paper Towels 1 $1019.90 $1010.19",
        ]
    );
    let text = purchase.text();
    for shown in ["2026-01-15", "Seattle", "Gold Star"] {
        assert!(text.contains(shown), "{shown} is missing from {text}");
    }
    assert_eq!(
        purchase.texts("thead th")[4..],
        ["Price", "Discount", "Price Paid", "Price Adjustments"]
    );
    assert_eq!(
        purchase.texts("tfoot th"),
        ["Order-wide discount", "Tax", "Total"]
    );
    assert_eq!(purchase.texts("tfoot td"), ["$10.00", "$2.05", "$1055.93"]);

    let list = Page::open(&owner, "/purchases").await;
    assert_eq!(
        list.texts("tbody tr"),
        ["2026-01-15 Seattle Gold Star $1055.93"]
    );
    assert_eq!(list.links("tbody a"), [purchase.path.as_str()]);

    let form = Page::open(&owner, &format!("{}/edit", purchase.path)).await;
    assert_eq!(form.values("input[name=price]")[..2], ["33.98", "1019.90"]);
    assert_eq!(form.values("input[name=discount]")[..2], ["4.00", ""]);
    assert_eq!(form.values("input[name=order_discount]"), ["10.00"]);
    assert_eq!(form.values("input[name=total]"), ["1055.93"]);
    let lines = form.values("input[name=line_id]");
    // Emptying a line removes it.
    let correction = [
        ("purchased_on", "2026-01-15"),
        ("warehouse", "Seattle"),
        ("membership_id", membership.as_str()),
        ("line_id", lines[0].as_str()),
        ("item_number", "1234567"),
        ("product_name", "Olive Oil 2 L"),
        ("quantity", "2"),
        ("price", "30.00"),
        ("discount", ""),
        ("line_id", lines[1].as_str()),
        ("item_number", ""),
        ("product_name", ""),
        ("quantity", ""),
        ("price", ""),
        ("discount", ""),
        ("order_discount", ""),
        ("tax", "2.05"),
        ("total", "32.05"),
    ];
    let corrected = form.submit(&owner, &purchase.path, &correction).await;
    assert_eq!((corrected.status, &corrected.path), (200, &purchase.path));
    assert_eq!(
        corrected.texts("tbody tr"),
        ["1234567 Olive Oil 2 L 2 $30.00 $30.00"]
    );
    assert_eq!(corrected.texts("tfoot th"), ["Tax", "Total"]);
    assert_eq!(corrected.texts("tfoot td"), ["$2.05", "$32.05"]);

    let product = Page::open(&owner, &corrected.links("tbody a")[0]).await;
    assert!(product.text().contains("Olive Oil 2 L"));
    assert_eq!(
        product.texts("tbody tr"),
        ["2026-01-15 Seattle 2 $30.00 $30.00"]
    );
    assert_eq!(product.links("tbody a"), [purchase.path.as_str()]);
}

#[tokio::test]
async fn a_product_can_be_renamed_categorised_and_marked_as_a_service() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = owner.post("/api/purchases").json(&json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [{ "item_number": "9000001", "name": "REG GAS", "quantity": 1, "price_cents": 4210 }],
        "tax_cents": 0,
        "total_cents": 4210,
    }));
    let purchase: Value = purchase.send().await.unwrap().json().await.unwrap();

    let page = Page::open(&owner, "/categories").await;
    let page = page
        .submit(&owner, "/categories", &[("name", "Food")])
        .await;
    assert_eq!((page.status, page.path.as_str()), (200, "/categories"));
    assert_eq!(page.values("input[name=name]"), ["Food", ""]);
    let rename = page.attributes("form", "action")[1].clone();
    let refused = page.submit(&owner, &rename, &[("name", " ")]).await;
    assert_eq!(refused.status, 422);
    assert!(refused.text().contains("Enter a name for the category."));
    let page = refused.submit(&owner, &rename, &[("name", "Fuel")]).await;
    assert_eq!(page.values("input[name=name]"), ["Fuel", ""]);

    let purchase_path = format!("/purchases/{}", purchase["id"]);
    let page = Page::open(&owner, &purchase_path).await;
    assert_eq!(page.texts("tbody tr"), ["9000001 REG GAS 1 $42.10 $42.10"]);
    let product_path = page.links("tbody a")[0].clone();
    let page = Page::open(&owner, &product_path).await;
    assert_eq!(page.values("input[name=name]"), ["REG GAS"]);
    assert_eq!(
        page.texts("select[name=category_id] option"),
        ["No category", "Fuel"]
    );
    assert!(
        page.texts("select[name=category_id] option[selected]")
            .is_empty()
    );
    assert!(page.values("input[name=is_service][checked]").is_empty());
    let category = page.values("select[name=category_id] option")[1].clone();

    let fields = [
        ("name", "Regular Gas"),
        ("category_id", category.as_str()),
        ("is_service", "on"),
    ];
    let refused = page
        .submit(
            &owner,
            &product_path,
            &[&[("name", "")], &fields[1..]].concat(),
        )
        .await;
    assert_eq!(refused.status, 422);
    assert!(refused.text().contains("Enter a name for the product."));
    let page = refused.submit(&owner, &product_path, &fields).await;

    assert_eq!((page.status, &page.path), (200, &product_path));
    assert_eq!(page.texts("h1"), ["Regular Gas"]);
    assert!(page.text().contains("Printed on the receipt as REG GAS"));
    assert_eq!(page.values("input[name=name]"), ["Regular Gas"]);
    assert_eq!(
        page.texts("select[name=category_id] option[selected]"),
        ["Fuel"]
    );
    assert_eq!(page.values("input[name=is_service][checked]").len(), 1);
    let page = Page::open(&owner, &purchase_path).await;
    assert_eq!(
        page.texts("tbody tr"),
        ["9000001 Regular Gas Service Fuel 1 $42.10 $42.10"]
    );

    // Leaving the box unticked and choosing no category undoes both.
    let page = Page::open(&owner, &product_path).await;
    let fields = [("name", "Regular Gas"), ("category_id", "")];
    page.submit(&owner, &product_path, &fields).await;
    let page = Page::open(&owner, &purchase_path).await;
    assert_eq!(
        page.texts("tbody tr"),
        ["9000001 Regular Gas 1 $42.10 $42.10"]
    );
}

#[tokio::test]
async fn a_document_can_be_attached_viewed_and_removed_on_the_page_of_its_purchase() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let purchase = owner.post("/api/purchases").json(&json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "price_cents": 1699 }],
        "tax_cents": 0,
        "total_cents": 1699,
    }));
    let purchase: Value = purchase.send().await.unwrap().json().await.unwrap();
    let purchase_path = format!("/purchases/{}", purchase["id"]);
    let attach_path = format!("{purchase_path}/documents");
    let photo = std::fs::read("tests/samples/costco/warehouse_receipt_photo.jpg").unwrap();

    let page = Page::open(&owner, &purchase_path).await;
    assert!(page.text().contains("No document is attached"));
    assert!(page.text().contains("at most 20 MB"));

    let refused = page
        .attach(&owner, &attach_path, "notes.txt", b"olive oil".to_vec())
        .await;
    assert_eq!((refused.status, &refused.path), (415, &attach_path));
    assert!(refused.text().contains("not a PDF, a JPEG or a PNG"));
    assert!(refused.text().contains("Olive Oil 2 L"));

    // A name is shown as text, whatever it contains.
    let name = "<img src=x onerror=alert(1)>.jpg";
    let page = refused
        .attach(&owner, &attach_path, name, photo.clone())
        .await;
    assert_eq!((page.status, &page.path), (200, &purchase_path));
    assert_eq!(page.texts(".documents li a:first-child"), [name]);
    assert!(page.texts(".documents img").is_empty());
    assert!(!page.text().contains("No document is attached"));

    let links = page.links(".documents a");
    assert_eq!(links.len(), 2);
    assert!(links[0].ends_with("/file") && links[1].ends_with("/download"));
    for link in &links {
        let sent = owner.get(link).send().await.unwrap();
        assert_eq!(sent.headers()["content-type"], "image/jpeg");
        assert_eq!(sent.bytes().await.unwrap(), photo);
    }

    let remove = page.attributes(".documents form", "action")[0].clone();
    let page = page.submit(&owner, &remove, &[]).await;
    assert_eq!((page.status, &page.path), (200, &purchase_path));
    assert!(page.text().contains("No document is attached"));
    let gone = owner.get(&links[0]).send().await.unwrap();
    assert_eq!(gone.status(), 404);
}

#[tokio::test]
async fn the_purchase_pages_send_people_who_are_not_signed_in_to_sign_in() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();

    for path in [
        "/memberships",
        "/categories",
        "/purchases",
        "/purchases/new",
        "/online-orders/new",
        "/purchases/1",
        "/products/1",
        "/documents/1/file",
        "/documents/1/download",
    ] {
        assert_eq!(Page::open(&visitor, path).await.path, "/sign-in", "{path}");
    }
}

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

    /// Chooses a file in the page's form that goes to `action` and sends it.
    async fn attach(&self, visitor: &Visitor, action: &str, name: &str, file: Vec<u8>) -> Self {
        let field = format!(
            "form[method=post][action='{action}'][enctype='multipart/form-data'] input[type=file]"
        );
        let field = self.attributes(&field, "name");
        let field = field.first().expect("no file field").clone();
        let file = Part::bytes(file).file_name(name.to_owned());
        let form = Form::new().part(field, file);
        Self::read(visitor.post(action).multipart(form).send().await.unwrap()).await
    }

    async fn read(response: Response) -> Self {
        Self {
            status: response.status().as_u16(),
            path: response.url().path().to_owned(),
            html: Html::parse_document(&response.text().await.unwrap()),
        }
    }

    fn text(&self) -> String {
        let text: String = self.html.root_element().text().collect();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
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

    fn values(&self, selector: &str) -> Vec<String> {
        self.attributes(selector, "value")
    }

    fn links(&self, selector: &str) -> Vec<String> {
        self.attributes(selector, "href")
    }

    fn attributes(&self, selector: &str, name: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| element.attr(name).unwrap_or_default().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn an_online_order_can_be_recorded_and_its_progress_changed() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;

    let list = Page::open(&owner, "/purchases").await;
    assert!(
        list.links("main a")
            .contains(&"/online-orders/new".to_owned())
    );
    let page = Page::open(&owner, "/online-orders/new").await;
    let membership = page.values("select[name=membership_id] option")[0].clone();
    let fields = [
        ("order_number", "1122334455"),
        ("purchased_on", "2026-03-02"),
        ("membership_id", membership.as_str()),
        ("line_id", ""),
        ("item_number", "4000123"),
        ("product_name", "Robot Vacuum"),
        ("quantity", ""),
        ("price", "299.99"),
        ("line_id", ""),
        ("item_number", "4000456"),
        ("product_name", "Bath Towels 6-pack"),
        ("quantity", "3"),
        ("price", "59.97"),
        ("shipping", "5.99"),
        ("fees", ""),
        ("tax", "36.90"),
        ("total", "402.85"),
    ];

    let order = page.submit(&owner, "/online-orders", &fields).await;

    assert_eq!(order.status, 200);
    assert!(order.path.starts_with("/purchases/"), "{}", order.path);
    assert_eq!(order.texts("h1"), ["Online Order"]);
    assert!(order.text().contains("1122334455"));
    assert_eq!(
        order.texts("tbody tr"),
        [
            "4000123 Robot Vacuum 1 Ordered $299.99 $299.99",
            "4000456 Bath Towels 6-pack 3 Ordered $59.97 $59.97",
        ]
    );
    assert_eq!(
        order.texts("tfoot th"),
        ["Shipping", "Fees", "Tax", "Total"]
    );
    assert_eq!(
        order.texts("tfoot td"),
        ["$5.99", "$0.00", "$36.90", "$402.85"]
    );

    // Two of the three packs of towels ship first.
    let towels = order.attributes("form.progress", "action")[1].clone();
    let split = [
        ("ordered", "1"),
        ("shipped", "2"),
        ("delivered", ""),
        ("cancelled", "0"),
    ];
    let shipped = order.submit(&owner, &towels, &split).await;
    assert_eq!((shipped.status, &shipped.path), (200, &order.path));
    assert_eq!(
        shipped.texts("tbody tr"),
        [
            "4000123 Robot Vacuum 1 Ordered $299.99 $299.99",
            "4000456 Bath Towels 6-pack 3 1 Ordered, 2 Shipped $59.97 $59.97",
        ]
    );
    assert_eq!(
        shipped.values(&format!("form[action='{towels}'] input")),
        ["1", "2", "0", "0"]
    );

    let refused = shipped
        .submit(&owner, &towels, &[("ordered", "1"), ("shipped", "1")])
        .await;
    assert_eq!(refused.status, 422);
    assert!(
        refused
            .text()
            .contains("must add up to the line's quantity of 3")
    );
    assert_eq!(refused.texts("tbody tr"), shipped.texts("tbody tr"));

    // The same order number again leads to the order that has it.
    let again = page.submit(&owner, "/online-orders", &fields).await;
    assert_eq!(again.status, 409);
    assert!(
        again
            .text()
            .contains("Online Order 1122334455 is already recorded.")
    );
    assert!(again.links("main a").contains(&order.path));
    assert_eq!(again.values("input[name=order_number]"), ["1122334455"]);

    let warehouse_purchase = [
        ("purchased_on", "2026-03-05"),
        ("warehouse", "Seattle"),
        ("membership_id", membership.as_str()),
        ("line_id", ""),
        ("item_number", "4000456"),
        ("product_name", ""),
        ("quantity", "1"),
        ("price", "19.99"),
        ("tax", ""),
        ("total", "19.99"),
    ];
    let form = Page::open(&owner, "/purchases/new").await;
    let recorded = form.submit(&owner, "/purchases", &warehouse_purchase).await;
    assert_eq!(recorded.status, 200);
    let list = Page::open(&owner, "/purchases").await;
    assert_eq!(
        list.texts("tbody tr"),
        [
            "2026-03-05 Seattle Gold Star $19.99",
            "2026-03-02 Online Order 1122334455 Gold Star $402.85",
        ]
    );
    let product = Page::open(&owner, &recorded.links("tbody a")[0]).await;
    assert_eq!(
        product.texts("tbody tr"),
        [
            "2026-03-05 Seattle 1 $19.99 $19.99",
            "2026-03-02 Online Order 1122334455 3 $59.97 $59.97",
        ]
    );
}

#[tokio::test]
async fn a_price_adjustment_can_be_recorded_corrected_and_removed() {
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
    let purchase: Value = response.json().await.unwrap();
    let page = Page::open(&owner, &format!("/purchases/{}", purchase["id"])).await;
    assert!(page.text().contains("A Price Adjustment is not a return"));
    let olive_oil = format!(
        "/purchases/{}/lines/{}/price-adjustments",
        purchase["id"], purchase["lines"][0]["id"]
    );

    let adjusted = page
        .submit(
            &owner,
            &olive_oil,
            &[("adjusted_on", "2026-01-29"), ("amount", "4.00")],
        )
        .await;
    assert_eq!((adjusted.status, &adjusted.path), (200, &page.path));
    // The Price Adjustment is beside Price Paid, which stays 27.98.
    assert_eq!(
        adjusted.texts("tbody tr"),
        [
            "1234567 Olive Oil 2 L 2 $33.98 $6.00 $27.98 $4.00",
            "7654321 Paper Towels 1 $19.99 $19.99",
        ]
    );
    let recorded = adjusted.attributes("form.price-adjustment", "action")[0].clone();
    assert!(recorded.starts_with(&olive_oil));
    assert_eq!(
        adjusted.values(&format!("form[action='{recorded}'] input")),
        ["2026-01-29", "4.00"]
    );

    let refused = adjusted
        .submit(
            &owner,
            &olive_oil,
            &[("adjusted_on", "2026-02-02"), ("amount", "24")],
        )
        .await;
    assert_eq!(refused.status, 422);
    assert!(
        refused
            .text()
            .contains("would total $28.00, more than the $27.98 paid for it")
    );
    let refused = adjusted
        .submit(
            &owner,
            &olive_oil,
            &[("adjusted_on", "2026-02-02"), ("amount", "four")],
        )
        .await;
    assert_eq!(refused.status, 422);
    assert!(
        refused
            .text()
            .contains("Enter the Price Adjustment in dollars and cents, like 4.00.")
    );
    assert_eq!(refused.texts("tbody tr"), adjusted.texts("tbody tr"));

    let corrected = adjusted
        .submit(
            &owner,
            &recorded,
            &[("adjusted_on", "2026-01-30"), ("amount", "5.5")],
        )
        .await;
    assert_eq!((corrected.status, &corrected.path), (200, &page.path));
    assert_eq!(
        corrected.values(&format!("form[action='{recorded}'] input")),
        ["2026-01-30", "5.50"]
    );
    assert_eq!(
        corrected.texts("tbody tr")[0],
        "1234567 Olive Oil 2 L 2 $33.98 $6.00 $27.98 $5.50"
    );

    let removed = corrected
        .submit(&owner, &format!("{recorded}/remove"), &[])
        .await;
    assert_eq!((removed.status, &removed.path), (200, &page.path));
    assert_eq!(removed.texts("tbody tr"), page.texts("tbody tr"));
    assert!(
        removed
            .attributes("form.price-adjustment", "action")
            .is_empty()
    );
}

#[tokio::test]
async fn an_online_order_can_be_corrected_in_the_pages() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let order = json!({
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
    });
    let response = owner.post("/api/online-orders").json(&order).send().await;
    let order: Value = response.unwrap().json().await.unwrap();
    let path = format!("/purchases/{}", order["id"]);
    let edit = format!("{path}/edit");
    let action = format!("/online-orders/{}", order["id"]);

    let page = Page::open(&owner, &path).await;
    assert!(page.links("main a").contains(&edit));
    let form = Page::open(&owner, &edit).await;
    assert_eq!(form.status, 200);
    assert_eq!(form.texts("h1"), ["Correct an Online Order"]);
    assert_eq!(form.values("input[name=order_number]"), ["1122334455"]);
    assert_eq!(form.values("input[name=shipping]"), ["5.99"]);
    assert_eq!(form.values("input[name=fees]"), ["2.50"]);
    assert_eq!(form.values("input[name=warehouse]"), [] as [&str; 0]);
    assert_eq!(form.values("input[name=price]")[..2], ["299.99", "59.97"]);
    let line_ids = form.values("input[name=line_id]");
    let membership = membership.to_string();
    // The vacuum cost less, and the fee was never charged.
    let fields = [
        ("order_number", "1122334455"),
        ("purchased_on", "2026-03-02"),
        ("membership_id", membership.as_str()),
        ("line_id", line_ids[0].as_str()),
        ("item_number", "4000123"),
        ("product_name", ""),
        ("quantity", "1"),
        ("price", "279.99"),
        ("discount", ""),
        ("line_id", line_ids[1].as_str()),
        ("item_number", "4000456"),
        ("product_name", ""),
        ("quantity", "3"),
        ("price", "59.97"),
        ("discount", ""),
        ("shipping", "5.99"),
        ("fees", ""),
        ("order_discount", ""),
        ("tax", "36.90"),
        ("total", "382.85"),
    ];

    let refused = form
        .submit(
            &owner,
            &action,
            &[&fields[..1], &[("purchased_on", "")], &fields[2..]].concat(),
        )
        .await;
    assert_eq!(refused.status, 422);
    assert_eq!(
        refused.texts(".error"),
        ["Enter the date of the purchase, like 2026-01-15."]
    );
    assert_eq!(refused.texts("h1"), ["Correct an Online Order"]);
    assert_eq!(refused.values("input[name=price]")[0], "279.99");

    let corrected = refused.submit(&owner, &action, &fields).await;
    assert_eq!((corrected.status, &corrected.path), (200, &path));
    assert_eq!(
        corrected.texts("tbody tr"),
        [
            "4000123 Robot Vacuum 1 Ordered $279.99 $279.99",
            "4000456 Bath Towels 6-pack 3 Ordered $59.97 $59.97",
        ]
    );
    assert_eq!(
        corrected.texts("tfoot td"),
        ["$5.99", "$0.00", "$36.90", "$382.85"]
    );
}
