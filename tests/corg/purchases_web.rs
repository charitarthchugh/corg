//! A smoke test of recording a Warehouse Purchase in the pages. The rules
//! behind them are tested through the API.

use reqwest::Response;
use scraper::{Html, Selector};

use crate::support::{Installation, Visitor};

#[tokio::test]
async fn a_warehouse_purchase_can_be_recorded_browsed_and_corrected() {
    let installation = Installation::with_owner().await;
    let owner = installation.signed_in_owner().await;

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
        ("line_id", ""),
        ("item_number", ""),
        ("product_name", ""),
        ("quantity", ""),
        ("price", ""),
        ("line_id", ""),
        ("item_number", "7654321"),
        ("product_name", "Paper Towels"),
        ("quantity", ""),
        ("price", "$1,019.9"),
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
            .contains("Enter the price of item 1234567 in dollars and cents")
    );
    assert_eq!(refused.values("input[name=warehouse]"), ["Seattle"]);
    assert_eq!(
        refused.values("input[name=product_name]")[..3],
        ["Olive Oil 2 L", "", "Paper Towels"]
    );

    let purchase = refused.submit(&owner, "/purchases", &fields).await;
    assert_eq!(purchase.status, 200);
    assert!(
        purchase.path.starts_with("/purchases/"),
        "{}",
        purchase.path
    );
    assert_eq!(
        purchase.texts("tbody tr"),
        [
            "1234567 Olive Oil 2 L 2 $33.98",
            "7654321 Paper Towels 1 $1019.90",
        ]
    );
    let text = purchase.text();
    for shown in ["2026-01-15", "Seattle", "Gold Star"] {
        assert!(text.contains(shown), "{shown} is missing from {text}");
    }
    assert_eq!(purchase.texts("tfoot th"), ["Tax", "Total"]);
    assert_eq!(purchase.texts("tfoot td"), ["$2.05", "$1055.93"]);

    let list = Page::open(&owner, "/purchases").await;
    assert_eq!(
        list.texts("tbody tr"),
        ["2026-01-15 Seattle Gold Star $1055.93"]
    );
    assert_eq!(list.links("tbody a"), [purchase.path.as_str()]);

    let form = Page::open(&owner, &format!("{}/edit", purchase.path)).await;
    assert_eq!(form.values("input[name=price]")[..2], ["33.98", "1019.90"]);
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
        ("line_id", lines[1].as_str()),
        ("item_number", ""),
        ("product_name", ""),
        ("quantity", ""),
        ("price", ""),
        ("tax", "2.05"),
        ("total", "32.05"),
    ];
    let corrected = form.submit(&owner, &purchase.path, &correction).await;
    assert_eq!((corrected.status, &corrected.path), (200, &purchase.path));
    assert_eq!(
        corrected.texts("tbody tr"),
        ["1234567 Olive Oil 2 L 2 $30.00"]
    );
    assert_eq!(corrected.texts("tfoot td"), ["$2.05", "$32.05"]);

    let product = Page::open(&owner, &corrected.links("tbody a")[0]).await;
    assert!(product.text().contains("Olive Oil 2 L"));
    assert_eq!(product.texts("tbody tr"), ["2026-01-15 Seattle 2 $30.00"]);
    assert_eq!(product.links("tbody a"), [purchase.path.as_str()]);
}

#[tokio::test]
async fn the_purchase_pages_send_people_who_are_not_signed_in_to_sign_in() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();

    for path in [
        "/memberships",
        "/purchases",
        "/purchases/new",
        "/purchases/1",
        "/products/1",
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
