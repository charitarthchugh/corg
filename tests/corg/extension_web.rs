//! A smoke test of connecting the browser extension in the pages. The
//! rules behind them are tested through the API.

use reqwest::Client;

use crate::support::{Installation, Page};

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
