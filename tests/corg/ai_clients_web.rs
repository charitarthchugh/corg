//! A smoke test of connecting an AI client in the pages. The rules behind
//! them are tested through the API and `/mcp`.

use reqwest::Client;
use serde_json::json;

use crate::support::{Installation, Page};

/// Asks `/mcp` for its tools with a connection code.
async fn check(installation: &Installation, code: &str) -> u16 {
    let version = "2026-07-28";
    let response = Client::new()
        .post(format!("{}/mcp", installation.address()))
        .bearer_auth(code)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", version)
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/list",
            "params": { "_meta": {
                "io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientInfo": { "name": "corg-tests", "version": "1.0.0" },
                "io.modelcontextprotocol/clientCapabilities": {},
            } },
        }))
        .send()
        .await
        .unwrap();
    response.status().as_u16()
}

#[tokio::test]
async fn a_person_connects_an_ai_client_and_revokes_its_access() {
    let installation = Installation::with_owner().await;
    let sam = installation.member("Sam").await;

    let purchases = Page::open(&sam, "/purchases").await;
    assert_eq!(
        purchases.attributes("nav a[href='/ai-clients']", "href"),
        ["/ai-clients"]
    );
    let page = Page::open(&sam, "/ai-clients").await;
    assert_eq!(page.status, 200);
    assert!(page.text().contains("No AI client is connected"));
    assert!(page.text().contains("cannot permanently remove"));

    let page = page
        .submit(
            &sam,
            "/ai-clients/connections",
            &[("name", "Sam's assistant")],
        )
        .await;
    assert_eq!(page.status, 200);
    let code = page.texts("code.connection-code");
    assert_eq!(code.len(), 1, "the code is shown");
    let code = code[0].trim().to_owned();
    assert_eq!(check(&installation, &code).await, 200);

    // The code is shown only that once.
    let page = Page::open(&sam, "/ai-clients").await;
    assert!(page.texts("code.connection-code").is_empty());
    assert!(page.text().contains("Sam's assistant"));
    let revoke = page.attributes("form[action$='/revoke']", "action");
    assert_eq!(revoke.len(), 1);

    // The connection is not on the page of the extension, and cannot be
    // revoked there.
    let extension = Page::open(&sam, "/extension").await;
    assert!(!extension.text().contains("Sam's assistant"));
    let elsewhere = revoke[0].replace("/ai-clients/", "/extension/");
    let refused = sam.post(&elsewhere).send().await.unwrap();
    assert_eq!(refused.status(), 404);
    assert_eq!(check(&installation, &code).await, 200);

    let page = page.submit(&sam, &revoke[0], &[]).await;
    assert_eq!((page.status, page.path.as_str()), (200, "/ai-clients"));
    assert!(page.text().contains("No AI client is connected"));
    assert_eq!(check(&installation, &code).await, 401);
}

#[tokio::test]
async fn a_connection_for_an_ai_client_without_a_name_is_refused_on_the_page() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let page = Page::open(&owner, "/ai-clients").await;

    let page = page
        .submit(&owner, "/ai-clients/connections", &[("name", " ")])
        .await;

    assert_eq!(page.status, 422);
    assert!(page.text().contains("Enter a name for the connection"));
}
