//! A smoke test of recording and matching a return in the pages. The rules
//! behind them are tested through the API.

use reqwest::multipart::{Form, Part};
use scraper::{Html, Selector};
use serde_json::json;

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

    fn attributes(&self, selector: &str, name: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| element.attr(name).unwrap_or_default().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn a_return_can_be_recorded_matched_and_unmatched_in_the_pages() {
    let installation = Installation::with_owner().await;
    for path in [
        "/returns",
        "/returns/new",
        "/returns/unmatched",
        "/returns/1",
    ] {
        let page = Page::open(&installation.visitor(), path).await;
        assert_eq!(page.path, "/sign-in", "{path}");
    }
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    for (purchased_on, quantity) in [("2026-01-15", 1), ("2026-01-22", 3)] {
        let purchase = json!({
            "purchased_on": purchased_on,
            "warehouse": "Seattle",
            "membership_id": membership,
            "lines": [{ "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": quantity, "price_cents": 1699 }],
            "tax_cents": 0,
            "total_cents": 1699,
        });
        let response = owner
            .post("/api/purchases")
            .json(&purchase)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
    }

    let home = Page::open(&owner, "/").await;
    assert!(
        home.attributes("main a", "href")
            .contains(&"/returns".to_owned())
    );
    let list = Page::open(&owner, "/returns").await;
    assert_eq!(
        list.texts("main p").last().unwrap(),
        "No return is recorded yet."
    );
    let links = list.attributes("main a", "href");
    assert_eq!(links, ["/returns/new", "/returns/unmatched"]);
    let form = Page::open(&owner, "/returns/new").await;
    let membership = form.attributes("select[name=membership_id] option", "value")[0].clone();
    let fields = [
        ("returned_on", "2026-02-01"),
        ("membership_id", membership.as_str()),
        ("item_number", "1234567"),
        ("product_name", ""),
        ("quantity", "2"),
        ("refund", "33.98"),
        ("item_number", ""),
        ("product_name", ""),
        ("quantity", ""),
        ("refund", ""),
        ("item_number", "7654321"),
        ("product_name", "Paper Towels"),
        ("quantity", ""),
        ("refund", "19.99"),
        ("refund_total", "59.42"),
    ];

    let refused = form
        .submit(
            &owner,
            "/returns",
            &[&fields[..5], &[("refund", "33.985")], &fields[6..]].concat(),
        )
        .await;
    assert_eq!(refused.status, 422);
    assert_eq!(
        refused.texts(".error"),
        ["Enter the refund for item number 1234567 in dollars and cents, like 12.99."]
    );
    assert_eq!(
        refused.attributes("input[name=item_number]", "value"),
        ["1234567", "", "7654321"]
    );

    let recorded = refused.submit(&owner, "/returns", &fields).await;
    assert_eq!(recorded.status, 200);
    assert!(recorded.path.starts_with("/returns/"), "{}", recorded.path);
    assert_eq!(
        recorded.texts("tbody tr"),
        [
            "1234567 Olive Oil 2 L 2 $33.98 Unmatched",
            "7654321 Paper Towels 1 $19.99 Unmatched",
        ]
    );
    assert_eq!(recorded.texts("tfoot th"), ["Refund total"]);
    assert_eq!(recorded.texts("tfoot td")[0], "$59.42");
    // Only the purchase line with two bottles Kept can take the two returned.
    assert_eq!(
        recorded.texts("form.match option"),
        ["2026-01-22 Seattle, 3 of 3 Kept"]
    );
    // It is also the Suggested Match, so the form starts on it.
    assert_eq!(
        recorded.texts("form.match .suggested"),
        ["Suggested Match: 2026-01-22 Seattle"]
    );
    assert_eq!(
        recorded.texts("form.match option[selected]"),
        ["2026-01-22 Seattle, 3 of 3 Kept"]
    );
    assert_eq!(
        recorded.texts("p.match"),
        ["Paper Towels, quantity 1: no purchase line of this product has that many Kept."]
    );
    let list = Page::open(&owner, "/returns").await;
    assert_eq!(list.texts("tbody tr"), ["2026-02-01 Gold Star $59.42"]);
    assert_eq!(list.attributes("tbody a", "href"), [recorded.path.as_str()]);
    let unmatched = Page::open(&owner, "/returns/unmatched").await;
    assert_eq!(
        unmatched.texts("tbody tr"),
        [
            "2026-02-01 Gold Star 1234567 Olive Oil 2 L 2 $33.98 2026-01-22 Seattle",
            "2026-02-01 Gold Star 7654321 Paper Towels 1 $19.99 None",
        ]
    );
    assert_eq!(
        unmatched.attributes("tbody a", "href"),
        [recorded.path.as_str(), recorded.path.as_str()]
    );

    // Someone else opens a later return of two more bottles.
    let later = [
        &[("returned_on", "2026-02-03")],
        &fields[1..6],
        &[("refund_total", "33.98")],
    ]
    .concat();
    let stale = form.submit(&owner, "/returns", &later).await;
    let other = stale.attributes("form.match", "action")[0].clone();

    let action = recorded.attributes("form.match", "action")[0].clone();
    let chosen = recorded.attributes("form.match option", "value")[0].clone();
    let matched = recorded
        .submit(&owner, &action, &[("purchase_line_id", chosen.as_str())])
        .await;
    assert_eq!((matched.status, &matched.path), (200, &recorded.path));
    assert_eq!(
        matched.texts("tbody tr"),
        [
            "1234567 Olive Oil 2 L 2 $33.98 2026-01-22 Seattle Undo match",
            "7654321 Paper Towels 1 $19.99 Unmatched",
        ]
    );
    let kept = Page::open(&owner, "/kept").await;
    assert_eq!(kept.texts("main h2"), ["Olive Oil 2 L: 2 Kept"]);
    let unmatched = Page::open(&owner, "/returns/unmatched").await;
    assert_eq!(
        unmatched.texts("tbody tr"),
        [
            "2026-02-03 Gold Star 1234567 Olive Oil 2 L 2 $33.98 None",
            "2026-02-01 Gold Star 7654321 Paper Towels 1 $19.99 None",
        ]
    );

    // The same goods cannot go back twice, by the same rule as in the API.
    let again = stale
        .submit(&owner, &other, &[("purchase_line_id", chosen.as_str())])
        .await;
    assert_eq!(again.status, 422);
    assert_eq!(
        again.texts(".error"),
        [
            "The return line is for 2, but only 1 can still be returned on that purchase line: 3 bought and 2 already returned."
        ]
    );

    let undo = matched.attributes("tbody form", "action")[0].clone();
    let undone = matched.submit(&owner, &undo, &[]).await;
    assert_eq!((undone.status, &undone.path), (200, &recorded.path));
    assert_eq!(undone.texts("tbody tr"), recorded.texts("tbody tr"));
    let kept = Page::open(&owner, "/kept").await;
    assert_eq!(kept.texts("main h2"), ["Olive Oil 2 L: 4 Kept"]);
}

#[tokio::test]
async fn a_document_can_be_attached_to_a_return_and_removed_in_the_pages() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let details = json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "refund_cents": 1699 }],
        "refund_total_cents": 1699,
    });
    let response = owner
        .post("/api/returns")
        .json(&details)
        .send()
        .await
        .unwrap();
    let a_return: serde_json::Value = response.json().await.unwrap();
    let path = format!("/returns/{}", a_return["id"]);
    let page = Page::open(&owner, &path).await;
    assert!(
        page.texts("main p")
            .contains(&"No document is attached to this return.".to_owned())
    );
    let action = format!("{path}/documents");
    let field = format!("form[action='{action}'][enctype='multipart/form-data'] input[type=file]");
    assert_eq!(page.attributes(&field, "name"), ["file"]);
    let attach = async |name: &str, contents: Vec<u8>| {
        let file = Part::bytes(contents).file_name(name.to_owned());
        let form = Form::new().part("file", file);
        Page::read(owner.post(&action).multipart(form).send().await.unwrap()).await
    };

    let refused = attach("notes.txt", b"1 x olive oil".to_vec()).await;
    assert_eq!((refused.status, &refused.path), (415, &action));
    assert_eq!(refused.texts(".error").len(), 1);
    assert_eq!(refused.texts("tbody tr"), page.texts("tbody tr"));

    let pdf = std::fs::read("tests/samples/costco/warehouse_return_receipt.pdf").unwrap();
    let attached = attach("return.pdf", pdf.clone()).await;
    assert_eq!((attached.status, &attached.path), (200, &path));
    assert_eq!(
        attached.texts(".documents li a"),
        ["return.pdf", "Download"]
    );
    let view = attached.attributes(".documents li a", "href")[0].clone();
    let viewed = owner.get(&view).send().await.unwrap();
    assert_eq!(viewed.bytes().await.unwrap(), pdf);

    let remove = attached.attributes(".documents form", "action")[0].clone();
    let removed = attached.submit(&owner, &remove, &[]).await;
    assert_eq!((removed.status, &removed.path), (200, &path));
    assert_eq!(removed.texts(".documents li"), [] as [&str; 0]);
}

#[tokio::test]
async fn a_return_can_be_corrected_in_the_pages() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    let details = json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 1, "refund_cents": 1699 },
            { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "refund_cents": 1999 },
        ],
        "refund_total_cents": 3698,
    });
    let response = owner
        .post("/api/returns")
        .json(&details)
        .send()
        .await
        .unwrap();
    let a_return: serde_json::Value = response.json().await.unwrap();
    let path = format!("/returns/{}", a_return["id"]);
    let edit = format!("{path}/edit");
    let visitor = installation.visitor();
    assert_eq!(Page::open(&visitor, &edit).await.path, "/sign-in");

    let page = Page::open(&owner, &path).await;
    assert!(page.attributes("main a", "href").contains(&edit));
    let form = Page::open(&owner, &edit).await;
    assert_eq!(form.status, 200);
    assert_eq!(form.texts("h1"), ["Correct a return"]);
    assert_eq!(
        form.attributes("input[name=returned_on]", "value"),
        ["2026-02-01"]
    );
    let item_numbers = form.attributes("input[name=item_number]", "value");
    assert_eq!(item_numbers[..2], ["1234567", "7654321"]);
    assert_eq!(
        form.attributes("input[name=refund]", "value")[..2],
        ["16.99", "19.99"]
    );
    let line_ids = form.attributes("input[name=line_id]", "value");
    let membership = membership.to_string();
    // Two bottles went back, not one, and the paper towels never did.
    let fields = [
        ("returned_on", "2026-02-02"),
        ("membership_id", membership.as_str()),
        ("item_number", "1234567"),
        ("line_id", line_ids[0].as_str()),
        ("product_name", ""),
        ("quantity", "2"),
        ("refund", "33.98"),
        ("item_number", ""),
        ("line_id", line_ids[1].as_str()),
        ("product_name", ""),
        ("quantity", ""),
        ("refund", ""),
        ("refund_total", "33.98"),
    ];

    let refused = form
        .submit(
            &owner,
            &path,
            &[&fields[..12], &[("refund_total", "a lot")]].concat(),
        )
        .await;
    assert_eq!(refused.status, 422);
    assert_eq!(
        refused.texts(".error"),
        ["Enter the refund total in dollars and cents, like 56.02."]
    );
    assert_eq!(refused.texts("h1"), ["Correct a return"]);
    assert_eq!(refused.attributes("input[name=quantity]", "value")[0], "2");

    let corrected = refused.submit(&owner, &path, &fields).await;
    assert_eq!((corrected.status, &corrected.path), (200, &path));
    assert_eq!(
        corrected.texts("tbody tr"),
        ["1234567 Olive Oil 2 L 2 $33.98 Unmatched"]
    );
    assert_eq!(corrected.texts("tfoot td")[0], "$33.98");
    assert_eq!(corrected.texts("dd")[0], "2026-02-02");
}
