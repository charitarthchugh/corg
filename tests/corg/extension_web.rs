//! A smoke test of connecting the browser extension in the pages. The
//! rules behind them are tested through the API.

use reqwest::{Client, Response};
use scraper::{Html, Selector};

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

    /// Fills in the form that goes to `action` and sends it.
    async fn submit(&self, visitor: &Visitor, action: &str, fields: &[(&str, &str)]) -> Self {
        let form = format!("form[method=post][action='{action}']");
        assert_eq!(self.texts(&format!("{form} button")).len(), 1, "{action}");
        for (name, _) in fields {
            let input = format!("{form} input[name={name}]");
            assert_eq!(self.attributes(&input, "name").len(), 1, "no field {name}");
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

    fn texts(&self, selector: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found.map(|e| e.text().collect::<String>()).collect()
    }

    fn attributes(&self, selector: &str, attribute: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .filter_map(|e| e.attr(attribute).map(str::to_owned))
            .collect()
    }
}

async fn check(installation: &Installation, code: &str) -> u16 {
    let address = installation.address();
    let request = Client::new().get(format!("{address}/api/extension"));
    let response = request.bearer_auth(code).send().await.unwrap();
    response.status().as_u16()
}

#[tokio::test]
async fn a_person_connects_the_extension_and_revokes_its_access() {
    let installation = Installation::with_owner().await;
    let sam = installation.member("Sam").await;

    let purchases = Page::open(&sam, "/purchases").await;
    assert_eq!(
        purchases.attributes("header nav a[href='/extension']", "href"),
        ["/extension"]
    );
    let page = Page::open(&sam, "/extension").await;
    assert_eq!(page.status, 200);
    assert!(
        page.text()
            .contains("may not comply with Costco's terms of use")
    );
    assert!(page.text().contains("No extension is connected."));

    let page = page
        .submit(&sam, "/extension/connections", &[("name", "Sam's laptop")])
        .await;
    assert_eq!(page.status, 200);
    let code = page.texts("code.connection-code");
    assert_eq!(code.len(), 1, "the code is shown");
    let code = code[0].trim().to_owned();
    assert_eq!(check(&installation, &code).await, 200);

    // The code is shown only that once.
    let page = Page::open(&sam, "/extension").await;
    assert!(page.texts("code.connection-code").is_empty());
    assert!(page.text().contains("Sam's laptop"));
    let revoke = page.attributes("form[action$='/revoke']", "action");
    assert_eq!(revoke.len(), 1);

    let page = page.submit(&sam, &revoke[0], &[]).await;
    assert_eq!((page.status, page.path.as_str()), (200, "/extension"));
    assert!(page.text().contains("No extension is connected."));
    assert_eq!(check(&installation, &code).await, 401);
}

#[tokio::test]
async fn a_connection_without_a_name_is_refused_on_the_page() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let page = Page::open(&owner, "/extension").await;

    let page = page
        .submit(&owner, "/extension/connections", &[("name", " ")])
        .await;

    assert_eq!(page.status, 422);
    assert!(page.text().contains("Enter a name for the connection"));
}
