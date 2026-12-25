//! The MCP server at `/mcp`: an AI client connects with a connection code
//! and works with the household's purchases and returns through tools.

use std::collections::BTreeSet;

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{
    Client, Method, Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};

use crate::support::{Installation, NAME, Visitor, sample, upload, warehouse_purchase};

/// The revision of MCP that the client in these tests speaks.
const PROTOCOL_VERSION: &str = "2026-07-28";

/// Makes a connection for an AI client, the way the AI Clients page does,
/// and returns the connection with its code.
async fn connect(person: &Visitor, name: &str) -> Value {
    let response = person
        .post("/api/ai-client-connections")
        .json(&json!({ "name": name }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// What a tool answered.
#[derive(Debug)]
struct Answer {
    /// Whether the tool refused.
    refused: bool,
    json: Value,
}

/// An AI client: it knows the installation's address and perhaps a
/// connection code, and has no cookies.
struct AiClient {
    address: String,
    code: Option<String>,
    client: Client,
}

impl AiClient {
    fn new(installation: &Installation, connection: &Value) -> Self {
        Self::with_code(installation, connection["code"].as_str().unwrap())
    }

    fn with_code(installation: &Installation, code: &str) -> Self {
        Self {
            code: Some(code.to_owned()),
            ..Self::without_code(installation)
        }
    }

    fn without_code(installation: &Installation) -> Self {
        Self {
            address: installation.address().to_owned(),
            code: None,
            client: Client::new(),
        }
    }

    /// Sends one request of MCP's HTTP transport, as the revision asks:
    /// the version, the client and the method are in the body and in the
    /// headers.
    async fn send(&self, method: &str, mut params: Value) -> Response {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientInfo": { "name": "corg-tests", "version": "1.0.0" },
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let mut request = self
            .client
            .post(format!("{}/mcp", self.address))
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL_VERSION)
            .header("Mcp-Method", method);
        if let Some(name) = params["name"].as_str() {
            request = request.header("Mcp-Name", name);
        }
        if let Some(code) = &self.code {
            request = request.bearer_auth(code);
        }
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        request.json(&body).send().await.unwrap()
    }

    /// The result of a request that Corg answered.
    async fn result(&self, method: &str, params: Value) -> Value {
        let response = self.send(method, params).await;
        assert_eq!(response.status(), 200, "{method}");
        let mut answer: Value = response.json().await.unwrap();
        assert!(answer["error"].is_null(), "{method}: {answer}");
        answer["result"].take()
    }

    /// The tools Corg offers, each with its description and input schema.
    async fn tools(&self) -> Vec<Value> {
        let listed = self.result("tools/list", json!({})).await;
        listed["tools"].as_array().unwrap().clone()
    }

    async fn call(&self, tool: &str, arguments: Value) -> Answer {
        let call = json!({ "name": tool, "arguments": arguments });
        let result = self.result("tools/call", call).await;
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        Answer {
            refused: result["isError"] == true,
            json: serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
        }
    }

    /// What a tool answered when it did what it was asked.
    async fn done(&self, tool: &str, arguments: Value) -> Value {
        let answer = self.call(tool, arguments).await;
        assert!(!answer.refused, "{tool}: {}", answer.json);
        answer.json
    }

    /// What a tool answered when it refused.
    async fn refused(&self, tool: &str, arguments: Value) -> Value {
        let answer = self.call(tool, arguments).await;
        assert!(answer.refused, "{tool}: {}", answer.json);
        answer.json
    }
}

#[tokio::test]
async fn an_ai_client_with_a_connection_code_lists_the_tools_and_calls_them() {
    let installation = Installation::with_owner().await;
    let sam = installation.member("Sam").await;
    sam.add_membership("Gold Star").await;
    let connection = connect(&sam, "Sam's assistant").await;
    assert_eq!(connection["name"], "Sam's assistant");
    let client = AiClient::new(&installation, &connection);

    let tools = client.tools().await;
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"list_memberships"), "{names:?}");

    let memberships = client.done("list_memberships", json!({})).await;
    assert_eq!(memberships, sam.get_json("/api/memberships").await);
}

/// Makes a connection for the browser extension.
async fn connect_extension(person: &Visitor, name: &str) -> Value {
    let response = person
        .post("/api/extension-connections")
        .json(&json!({ "name": name }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

/// Asks the extension's own route who a code is for.
async fn extension_check(installation: &Installation, code: &str) -> u16 {
    let address = installation.address();
    let request = Client::new().get(format!("{address}/api/extension"));
    let response = request.bearer_auth(code).send().await.unwrap();
    response.status().as_u16()
}

#[tokio::test]
async fn mcp_is_refused_without_the_connection_code_of_an_ai_client() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let stranger = AiClient::without_code(&installation);
    let refused = stranger.send("tools/list", json!({})).await;
    assert_eq!(refused.status(), 401);
    assert_eq!(refused.headers()["www-authenticate"], "Bearer");
    let refused: Value = refused.json().await.unwrap();
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("connection code does not work"), "{error}");
    assert!(error.contains("in AI Clients"), "{error}");

    let guessing = AiClient::with_code(&installation, &"0".repeat(64));
    assert_eq!(guessing.send("tools/list", json!({})).await.status(), 401);
    let called = guessing
        .send(
            "tools/call",
            json!({ "name": "list_memberships", "arguments": {} }),
        )
        .await;
    assert_eq!(called.status(), 401);

    // Nor does a signed-in browser count as a connected AI client.
    let signed_in = owner
        .post("/mcp")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", PROTOCOL_VERSION)
        .header("Mcp-Method", "tools/list")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .send()
        .await
        .unwrap();
    assert_eq!(signed_in.status(), 401);
}

#[tokio::test]
async fn a_connection_code_works_for_one_kind_of_client_only() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let for_extension = connect_extension(&owner, "Desktop").await;
    let for_ai_client = connect(&owner, "Assistant").await;
    let extension_code = for_extension["code"].as_str().unwrap();
    let ai_client_code = for_ai_client["code"].as_str().unwrap();

    let with_extension_code = AiClient::with_code(&installation, extension_code);
    let refused = with_extension_code.send("tools/list", json!({})).await;
    assert_eq!(refused.status(), 401);
    assert_eq!(extension_check(&installation, ai_client_code).await, 401);

    // Each works where it was made for.
    assert_eq!(extension_check(&installation, extension_code).await, 200);
    let client = AiClient::with_code(&installation, ai_client_code);
    assert!(!client.tools().await.is_empty());
}

#[tokio::test]
async fn a_person_sees_and_revokes_their_ai_client_connections_apart_from_the_extensions() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    connect_extension(&sam, "Sam's laptop").await;
    let kept = connect(&sam, "Assistant at home").await;
    let lost = connect(&sam, "Assistant at work").await;
    assert!(lost["code"].as_str().unwrap().len() >= 32);

    // The code is shown once, and only to the person who made it.
    let listed = sam.get_json("/api/ai-client-connections").await;
    assert_eq!(
        listed,
        json!([
            { "id": kept["id"], "name": "Assistant at home", "connected_at": kept["connected_at"] },
            { "id": lost["id"], "name": "Assistant at work", "connected_at": lost["connected_at"] },
        ])
    );
    let of_extension = sam.get_json("/api/extension-connections").await;
    assert_eq!(of_extension.as_array().unwrap().len(), 1);
    assert_eq!(of_extension[0]["name"], "Sam's laptop");
    assert_eq!(
        owner.get_json("/api/ai-client-connections").await,
        json!([])
    );

    // Not even the Owner can revoke another person's connection, and a
    // connection is not revoked as one of the other kind.
    let path = format!("/api/ai-client-connections/{}", lost["id"]);
    assert_eq!(owner.delete(&path).send().await.unwrap().status(), 404);
    let as_extension = format!("/api/extension-connections/{}", lost["id"]);
    let refused = sam.delete(&as_extension).send().await.unwrap();
    assert_eq!(refused.status(), 404);
    let lost_client = AiClient::new(&installation, &lost);
    assert!(!lost_client.tools().await.is_empty());

    assert_eq!(sam.delete(&path).send().await.unwrap().status(), 204);

    let refused = lost_client.send("tools/list", json!({})).await;
    assert_eq!(refused.status(), 401);
    let listed = sam.get_json("/api/ai-client-connections").await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert!(!AiClient::new(&installation, &kept).tools().await.is_empty());
}

#[tokio::test]
async fn a_connection_for_an_ai_client_needs_a_name_and_a_person_who_is_signed_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let client = AiClient::new(&installation, &connect(&owner, "Assistant").await);

    let nameless = owner
        .post("/api/ai-client-connections")
        .json(&json!({ "name": "  " }))
        .send()
        .await
        .unwrap();
    assert_eq!(nameless.status(), 422);
    let nameless: Value = nameless.json().await.unwrap();
    let error = nameless["error"].as_str().unwrap();
    assert!(error.contains("the name of the AI client"), "{error}");

    // A connection code does not make another connection.
    let with_code = Client::new()
        .post(format!(
            "{}/api/ai-client-connections",
            installation.address()
        ))
        .bearer_auth(client.code.as_deref().unwrap())
        .json(&json!({ "name": "Another" }))
        .send()
        .await
        .unwrap();
    assert_eq!(with_code.status(), 401);
}

#[tokio::test]
async fn removing_a_person_ends_their_ai_client_connections() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let client = AiClient::new(&installation, &connect(&sam, "Sam's assistant").await);
    assert!(!client.tools().await.is_empty());
    let people = owner.get_json("/api/people").await;
    let sam_id = people[1]["id"].as_i64().unwrap();

    let removed = owner
        .delete(&format!("/api/people/{sam_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(removed.status(), 204);

    assert_eq!(client.send("tools/list", json!({})).await.status(), 401);
}

#[tokio::test]
async fn an_older_ai_client_opens_with_a_handshake() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let connection = connect(&owner, "Assistant").await;
    let post = |body: Value| {
        Client::new()
            .post(format!("{}/mcp", installation.address()))
            .bearer_auth(connection["code"].as_str().unwrap())
            .header("Accept", "application/json, text/event-stream")
            .json(&body)
    };

    let initialized = post(json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "corg-tests", "version": "1.0.0" },
        },
    }))
    .send()
    .await
    .unwrap();
    assert_eq!(initialized.status(), 200);
    // Corg keeps no session.
    assert!(initialized.headers().get("mcp-session-id").is_none());
    let initialized: Value = initialized.json().await.unwrap();
    assert_eq!(initialized["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(initialized["result"]["serverInfo"]["name"], "corg");
    assert!(initialized["result"]["capabilities"]["tools"].is_object());
    // Corg tells the AI client what it is not permitted to do.
    let instructions = initialized["result"]["instructions"].as_str().unwrap();
    for not_permitted in [
        "You are not permitted to take a Cardholder off a membership",
        "or to take a Price Adjustment off a purchase line",
        "Do not get the same result in a different way",
    ] {
        assert!(instructions.contains(not_permitted), "{instructions}");
    }

    let noted = post(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    assert_eq!(noted.send().await.unwrap().status(), 202);

    let listed = post(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .header("MCP-Protocol-Version", "2025-06-18")
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), 200);
    let listed: Value = listed.json().await.unwrap();
    assert!(!listed["result"]["tools"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn mcp_takes_only_posts_and_no_request_from_a_page_of_another_site() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let connection = connect(&owner, "Assistant").await;
    let code = connection["code"].as_str().unwrap();
    let address = installation.address();

    // There is no stream to listen on and no session to end.
    let listening = Client::new()
        .get(format!("{address}/mcp"))
        .bearer_auth(code)
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(listening.status(), 405);
    let ending = Client::new()
        .delete(format!("{address}/mcp"))
        .bearer_auth(code)
        .send()
        .await
        .unwrap();
    assert_eq!(ending.status(), 405);

    let list = |origin: &str| {
        Client::new()
            .post(format!("{address}/mcp"))
            .bearer_auth(code)
            .header("Origin", origin)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL_VERSION)
            .header("Mcp-Method", "tools/list")
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/list",
                "params": { "_meta": {
                    "io.modelcontextprotocol/protocolVersion": PROTOCOL_VERSION,
                    "io.modelcontextprotocol/clientInfo": { "name": "corg-tests", "version": "1.0.0" },
                    "io.modelcontextprotocol/clientCapabilities": {},
                } },
            }))
            .send()
    };
    assert_eq!(
        list("https://elsewhere.example").await.unwrap().status(),
        403
    );
    assert_eq!(list(address).await.unwrap().status(), 200);
}

/// A file that Corg takes for a PDF.
const PDF: &[u8] = b"%PDF-1.4\nA receipt.";

/// The tools that only read.
const READERS: [&str; 14] = [
    "get_dashboard",
    "get_product",
    "get_purchase",
    "get_return",
    "list_categories",
    "list_kept",
    "list_memberships",
    "list_needs_review",
    "list_purchase_documents",
    "list_purchases",
    "list_return_documents",
    "list_returns",
    "list_trash",
    "list_unmatched_return_lines",
];

/// The tools that change something. With [`READERS`] and
/// `list_warehouses` they are every tool there is.
const WRITERS: [&str; 26] = [
    "add_cardholder",
    "add_category",
    "add_membership",
    "approve_purchase",
    "approve_return",
    "attach_document_to_purchase",
    "attach_document_to_return",
    "change_product",
    "change_progress",
    "confirm_match",
    "correct_online_order",
    "correct_price_adjustment",
    "correct_return",
    "correct_warehouse_purchase",
    "delete_purchase",
    "delete_return",
    "import_document",
    "record_online_order",
    "record_price_adjustment",
    "record_return",
    "record_warehouse_purchase",
    "rename_category",
    "rename_membership",
    "restore_purchase",
    "restore_return",
    "undo_match",
];

/// Sends `body` to `path` and returns what Corg answered with `status`.
async fn post(person: &Visitor, path: &str, body: &Value, status: u16) -> Value {
    let response = person.post(path).json(body).send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    response.json().await.unwrap()
}

/// What the API answers when it refuses with `status`.
async fn api_refusal(response: Response, status: u16) -> Value {
    assert_eq!(response.status(), status);
    response.json().await.unwrap()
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

/// A return of one bottle of olive oil for $10.00.
fn a_bottle_back(membership: i64) -> Value {
    json!({
        "returned_on": "2026-02-01",
        "membership_id": membership,
        "lines": [{ "item_number": "1234567", "quantity": 1, "refund_cents": 1000 }],
        "refund_total_cents": 1000,
    })
}

/// A file as a tool takes it.
fn given(name: &str, contents: &[u8]) -> Value {
    json!({ "name": name, "content_base64": STANDARD.encode(contents) })
}

/// `arguments` with the fields of `more` added.
fn with(mut arguments: Value, more: Value) -> Value {
    for (name, value) in more.as_object().unwrap() {
        arguments[name] = value.clone();
    }
    arguments
}

/// Sam, a Member, with a membership and an AI client of their own.
struct Household {
    installation: Installation,
    owner: Visitor,
    sam: Visitor,
    client: AiClient,
    membership: i64,
}

impl Household {
    async fn new() -> Self {
        let installation = Installation::with_owner().await;
        let owner = installation.owner().await;
        let sam = installation.member("Sam").await;
        let membership = owner.add_membership("Gold Star").await;
        let client = AiClient::new(&installation, &connect(&sam, "Sam's assistant").await);
        Self {
            installation,
            owner,
            sam,
            client,
            membership,
        }
    }

    /// The Owner records three bottles of olive oil and a pack of paper
    /// towels, through the API.
    async fn oil_and_towels(&self) -> Value {
        let lines = [
            ("1234567", "Olive Oil 2 L", 3),
            ("7654321", "Paper Towels", 1),
        ];
        let purchase = warehouse_purchase(self.membership, "2026-01-15", &lines);
        post(&self.owner, "/api/purchases", &purchase, 201).await
    }
}

#[tokio::test]
async fn each_tool_says_what_it_does_and_the_tools_that_only_read_are_marked() {
    let household = Household::new().await;
    let tools = household.client.tools().await;

    let names: BTreeSet<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    let mut expected: BTreeSet<&str> = READERS.into_iter().chain(WRITERS).collect();
    expected.insert("list_warehouses");
    assert_eq!(names, expected);
    assert_eq!(tools.len(), expected.len(), "a tool is listed twice");

    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        let description = tool["description"].as_str().unwrap_or_default();
        assert!(description.len() > 20, "{name} does not say what it does");
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object", "{name}");
        // Every argument says what it is, also inside a line.
        let mut described = vec![schema];
        if let Some(definitions) = schema["$defs"].as_object() {
            described.extend(definitions.values());
        }
        for part in described {
            for (argument, of) in part["properties"].as_object().into_iter().flatten() {
                let says = of["description"].as_str().unwrap_or_default();
                assert!(!says.is_empty(), "{name}: {argument} is not described");
                assert!(!says.contains('['), "{name}: {argument}: {says}");
            }
        }
        let reads_only = READERS.contains(&name) || name == "list_warehouses";
        let hint = &tool["annotations"]["readOnlyHint"];
        assert_eq!(hint, &json!(reads_only), "{name}");
    }

    // The schemas speak the glossary's language.
    let record = tools
        .iter()
        .find(|tool| tool["name"] == "record_warehouse_purchase");
    let record = record.unwrap();
    assert!(
        record["description"]
            .as_str()
            .unwrap()
            .contains("Warehouse Purchase")
    );
    let required = record["inputSchema"]["required"].as_array().unwrap();
    for argument in [
        "purchased_on",
        "warehouse",
        "membership_id",
        "lines",
        "total_cents",
    ] {
        assert!(required.contains(&json!(argument)), "{argument}");
    }
    let confirm = tools
        .iter()
        .find(|tool| tool["name"] == "confirm_match")
        .unwrap();
    assert!(
        confirm["description"]
            .as_str()
            .unwrap()
            .contains("Suggested Match")
    );
    let properties = confirm["inputSchema"]["properties"].as_object().unwrap();
    let arguments: BTreeSet<&str> = properties.keys().map(String::as_str).collect();
    let expected = ["purchase_line_id", "return_id", "return_line_id"];
    assert_eq!(arguments, expected.into_iter().collect());
}

#[tokio::test]
async fn the_tools_that_read_answer_as_their_api_routes() {
    let household = Household::new().await;
    let Household {
        owner,
        client,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let purchase_id = &purchase["id"];
    let oil_line = &purchase["lines"][0]["id"];
    post(
        owner,
        "/api/online-orders",
        &vacuum_and_towels(*membership),
        201,
    )
    .await;
    let food = post(owner, "/api/categories", &json!({ "name": "Food" }), 201).await;
    let adjustment = json!({ "adjusted_on": "2026-01-20", "amount_cents": 150 });
    let adjustments = format!("/api/purchases/{purchase_id}/lines/{oil_line}/price-adjustments");
    post(owner, &adjustments, &adjustment, 201).await;
    let file = Part::bytes(PDF.to_vec()).file_name("receipt.pdf");
    let attached = owner
        .post(&format!("/api/purchases/{purchase_id}/documents"))
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    assert_eq!(attached.status(), 201);
    // Two returns of a bottle: one with a confirmed match, one Unmatched.
    let matched = post(owner, "/api/returns", &a_bottle_back(*membership), 201).await;
    let matched_id = &matched["id"];
    let path = format!(
        "/api/returns/{matched_id}/lines/{}/match",
        matched["lines"][0]["id"]
    );
    let chosen = json!({ "purchase_line_id": oil_line });
    assert_eq!(
        owner
            .put(&path)
            .json(&chosen)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    post(owner, "/api/returns", &a_bottle_back(*membership), 201).await;
    let wrong = sample("warehouse_receipt_wrong_total.html");
    assert_eq!(
        upload(owner, *membership, "receipt.html", wrong)
            .await
            .status(),
        201
    );
    let in_trash = warehouse_purchase(*membership, "2026-01-02", &[("5550001", "Batteries", 1)]);
    let in_trash = post(owner, "/api/purchases", &in_trash, 201).await;
    let deleted = owner.delete(&format!("/api/purchases/{}", in_trash["id"]));
    assert_eq!(deleted.send().await.unwrap().status(), 200);
    let product_id = &purchase["lines"][0]["product"]["id"];

    let a_purchase = json!({ "purchase_id": purchase_id });
    let a_return = json!({ "return_id": matched_id });
    for (tool, arguments, path) in [
        ("get_dashboard", json!({}), "/api/dashboard".to_owned()),
        ("list_kept", json!({}), "/api/kept".to_owned()),
        ("list_warehouses", json!({}), "/api/warehouses".to_owned()),
        ("list_memberships", json!({}), "/api/memberships".to_owned()),
        ("list_purchases", json!({}), "/api/purchases".to_owned()),
        (
            "get_purchase",
            a_purchase.clone(),
            format!("/api/purchases/{purchase_id}"),
        ),
        (
            "get_product",
            json!({ "product_id": product_id }),
            format!("/api/products/{product_id}"),
        ),
        ("list_categories", json!({}), "/api/categories".to_owned()),
        ("list_returns", json!({}), "/api/returns".to_owned()),
        (
            "get_return",
            a_return.clone(),
            format!("/api/returns/{matched_id}"),
        ),
        (
            "list_unmatched_return_lines",
            json!({}),
            "/api/return-lines/unmatched".to_owned(),
        ),
        (
            "list_purchase_documents",
            a_purchase,
            format!("/api/purchases/{purchase_id}/documents"),
        ),
        (
            "list_return_documents",
            a_return,
            format!("/api/returns/{matched_id}/documents"),
        ),
        (
            "list_needs_review",
            json!({}),
            "/api/needs-review".to_owned(),
        ),
        ("list_trash", json!({}), "/api/trash".to_owned()),
    ] {
        let answered = client.done(tool, arguments).await;
        assert_eq!(answered, owner.get_json(&path).await, "{tool}");
    }
    // What was compared was not empty.
    assert_eq!(
        client.done("list_categories", json!({})).await,
        json!([food])
    );
    let unmatched = client.done("list_unmatched_return_lines", json!({})).await;
    assert_eq!(unmatched[0]["suggested_match"]["id"], *oil_line);
    assert_eq!(
        client.done("list_kept", json!({})).await[0]["kept_quantity"],
        2
    );
    let trash = client.done("list_trash", json!({})).await;
    assert_eq!(trash["purchases"][0]["id"], in_trash["id"]);
    let needs_review = client.done("list_needs_review", json!({})).await;
    assert_eq!(needs_review["purchases"].as_array().unwrap().len(), 1);

    // The same JSON is there as structured content.
    let call = json!({ "name": "get_purchase", "arguments": { "purchase_id": purchase_id } });
    let result = client.result("tools/call", call).await;
    assert_eq!(
        result["structuredContent"],
        owner
            .get_json(&format!("/api/purchases/{purchase_id}"))
            .await
    );
    assert_eq!(result["isError"], false);
}

#[tokio::test]
async fn what_a_tool_records_shows_the_person_who_connected_as_who_added_it() {
    let household = Household::new().await;
    let Household {
        owner,
        sam,
        client,
        membership,
        ..
    } = &household;

    let lines = [("1234567", "Olive Oil 2 L", 3)];
    let purchase = warehouse_purchase(*membership, "2026-01-15", &lines);
    let purchase = client.done("record_warehouse_purchase", purchase).await;
    assert_eq!(purchase["added_by"], "Sam");
    assert_eq!(purchase["kind"], "warehouse");
    assert_eq!(
        purchase,
        sam.get_json(&format!("/api/purchases/{}", purchase["id"]))
            .await
    );

    let order = client
        .done("record_online_order", vacuum_and_towels(*membership))
        .await;
    assert_eq!(order["added_by"], "Sam");
    assert_eq!(order["order_number"], "1122334455");
    assert_eq!(
        order,
        sam.get_json(&format!("/api/purchases/{}", order["id"]))
            .await
    );

    let a_return = client
        .done("record_return", a_bottle_back(*membership))
        .await;
    assert_eq!(a_return["added_by"], "Sam");
    assert_eq!(
        a_return,
        sam.get_json(&format!("/api/returns/{}", a_return["id"]))
            .await
    );

    let attach = with(
        json!({ "purchase_id": purchase["id"] }),
        given("receipt.pdf", PDF),
    );
    let document = client.done("attach_document_to_purchase", attach).await;
    assert_eq!(document["added_by"], "Sam");
    assert_eq!(document["size_bytes"], PDF.len());
    let listed = sam
        .get_json(&format!("/api/purchases/{}/documents", purchase["id"]))
        .await;
    assert_eq!(listed, json!([document]));
    let file = sam
        .get(&format!("/api/documents/{}/file", document["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(file.bytes().await.unwrap(), PDF);
    let attach = with(
        json!({ "return_id": a_return["id"] }),
        given("return.pdf", PDF),
    );
    let document = client.done("attach_document_to_return", attach).await;
    assert_eq!(document["added_by"], "Sam");
    let listed = sam
        .get_json(&format!("/api/returns/{}/documents", a_return["id"]))
        .await;
    assert_eq!(listed, json!([document]));

    // The Owner sees the same, and their own AI client records as them.
    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let own = AiClient::new(&household.installation, &connect(owner, "Assistant").await);
    let more = warehouse_purchase(*membership, "2026-01-16", &[("5550001", "Batteries", 1)]);
    assert_eq!(
        own.done("record_warehouse_purchase", more).await["added_by"],
        NAME
    );
}

#[tokio::test]
async fn tools_correct_purchases_and_move_the_progress_of_an_online_order() {
    let household = Household::new().await;
    let Household {
        sam,
        client,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let id = &purchase["id"];

    let lines = [("1234567", "Olive Oil 2 L", 2)];
    let mut correction = warehouse_purchase(*membership, "2026-01-16", &lines);
    correction["lines"][0]["id"] = purchase["lines"][0]["id"].clone();
    let corrected = with(json!({ "purchase_id": id }), correction.clone());
    let corrected = client.done("correct_warehouse_purchase", corrected).await;
    assert_eq!(corrected["purchased_on"], "2026-01-16");
    assert_eq!(corrected["lines"].as_array().unwrap().len(), 1);
    assert_eq!(corrected["lines"][0]["quantity"], 2);
    // The Owner recorded it, and a correction does not change that.
    assert_eq!(corrected["added_by"], NAME);
    assert_eq!(
        corrected,
        sam.get_json(&format!("/api/purchases/{id}")).await
    );

    let order = client
        .done("record_online_order", vacuum_and_towels(*membership))
        .await;
    let order_id = &order["id"];
    let towels = &order["lines"][1]["id"];
    let progress = json!({
        "purchase_id": order_id, "purchase_line_id": towels, "shipped": 2, "delivered": 1,
    });
    let moved = client.done("change_progress", progress).await;
    let progress = json!({ "ordered": 0, "shipped": 2, "delivered": 1, "cancelled": 0 });
    assert_eq!(moved["lines"][1]["progress"], progress);
    assert_eq!(
        moved,
        sam.get_json(&format!("/api/purchases/{order_id}")).await
    );

    let mut correction = vacuum_and_towels(*membership);
    correction["purchased_on"] = json!("2026-03-03");
    correction["lines"][0]["id"] = order["lines"][0]["id"].clone();
    correction["lines"][1]["id"] = towels.clone();
    let corrected = with(json!({ "purchase_id": order_id }), correction);
    let corrected = client.done("correct_online_order", corrected).await;
    assert_eq!(corrected["purchased_on"], "2026-03-03");
    assert_eq!(
        corrected,
        sam.get_json(&format!("/api/purchases/{order_id}")).await
    );
}

#[tokio::test]
async fn tools_manage_memberships_cardholders_categories_and_products() {
    let household = Household::new().await;
    let Household {
        owner,
        sam,
        client,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let sam_id = owner.get_json("/api/people").await[1]["id"].clone();

    let executive = client
        .done("add_membership", json!({ "name": " Executive " }))
        .await;
    assert_eq!(
        executive,
        json!({ "id": executive["id"], "name": "Executive", "cardholders": [] })
    );
    let renamed = json!({ "membership_id": membership, "name": "Gold" });
    assert_eq!(
        client.done("rename_membership", renamed).await["name"],
        "Gold"
    );
    let on = json!({ "membership_id": membership, "person_id": sam_id });
    let with_sam = client.done("add_cardholder", on.clone()).await;
    assert_eq!(
        with_sam["cardholders"],
        json!([{ "id": sam_id, "name": "Sam" }])
    );
    assert_eq!(
        json!([with_sam, executive]),
        sam.get_json("/api/memberships").await
    );
    // No tool takes a Cardholder off: a person does that in Corg.
    assert!(is_refused(client, "remove_cardholder", on).await);
    assert_eq!(
        sam.get_json("/api/memberships").await[0]["cardholders"],
        json!([{ "id": sam_id, "name": "Sam" }])
    );

    let food = client.done("add_category", json!({ "name": "Food" })).await;
    let renamed = json!({ "category_id": food["id"], "name": "Groceries" });
    let groceries = client.done("rename_category", renamed).await;
    assert_eq!(groceries, json!({ "id": food["id"], "name": "Groceries" }));
    assert_eq!(sam.get_json("/api/categories").await, json!([groceries]));

    let product_id = &purchase["lines"][0]["product"]["id"];
    let changes =
        json!({ "product_id": product_id, "name": "Olive Oil", "category_id": food["id"] });
    let changed = client.done("change_product", changes).await;
    assert_eq!(changed["name"], "Olive Oil");
    assert_eq!(changed["category"], groceries);
    assert_eq!(
        changed,
        sam.get_json(&format!("/api/products/{product_id}")).await
    );
    // What is left out stays, and null takes the product out of its category.
    let changes = json!({ "product_id": product_id, "is_service": true });
    let changed = client.done("change_product", changes).await;
    assert_eq!(
        (&changed["name"], &changed["category"]),
        (&json!("Olive Oil"), &groceries)
    );
    assert_eq!(changed["is_service"], true);
    let changes = json!({ "product_id": product_id, "category_id": null });
    assert_eq!(
        client.done("change_product", changes).await["category"],
        json!(null)
    );
}

#[tokio::test]
async fn tools_record_returns_and_confirm_and_undo_matches() {
    let household = Household::new().await;
    let Household {
        sam,
        client,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let oil_line = &purchase["lines"][0]["id"];

    let a_return = client
        .done("record_return", a_bottle_back(*membership))
        .await;
    let return_id = &a_return["id"];
    let line_id = &a_return["lines"][0]["id"];
    let unmatched = client.done("list_unmatched_return_lines", json!({})).await;
    assert_eq!(unmatched[0]["id"], *line_id);
    assert_eq!(unmatched[0]["suggested_match"]["id"], *oil_line);

    let on_line = json!({ "return_id": return_id, "return_line_id": line_id });
    let chosen = with(on_line.clone(), json!({ "purchase_line_id": oil_line }));
    let matched = client.done("confirm_match", chosen).await;
    assert_eq!(
        matched,
        sam.get_json(&format!("/api/returns/{return_id}")).await
    );
    assert_eq!(
        client.done("list_unmatched_return_lines", json!({})).await,
        json!([])
    );
    assert_eq!(sam.get_json("/api/kept").await[0]["kept_quantity"], 2);

    let undone = client.done("undo_match", on_line).await;
    assert_eq!(
        undone,
        sam.get_json(&format!("/api/returns/{return_id}")).await
    );
    assert_eq!(sam.get_json("/api/kept").await[0]["kept_quantity"], 3);

    let mut correction = a_bottle_back(*membership);
    correction["returned_on"] = json!("2026-02-02");
    correction["lines"][0]["id"] = line_id.clone();
    let corrected = with(json!({ "return_id": return_id }), correction);
    let corrected = client.done("correct_return", corrected).await;
    assert_eq!(corrected["returned_on"], "2026-02-02");
    assert_eq!(corrected["added_by"], "Sam");
    assert_eq!(
        corrected,
        sam.get_json(&format!("/api/returns/{return_id}")).await
    );
}

#[tokio::test]
async fn tools_record_and_correct_price_adjustments_and_do_not_remove_them() {
    let household = Household::new().await;
    let Household { sam, client, .. } = &household;
    let purchase = household.oil_and_towels().await;
    let id = &purchase["id"];
    let on_line = json!({ "purchase_id": id, "purchase_line_id": purchase["lines"][0]["id"] });

    let adjustment = json!({ "adjusted_on": "2026-01-20", "amount_cents": 150 });
    let adjusted = client
        .done("record_price_adjustment", with(on_line.clone(), adjustment))
        .await;
    let recorded = &adjusted["lines"][0]["price_adjustments"];
    let adjustment_id = &recorded[0]["id"];
    let expected =
        json!([{ "id": adjustment_id, "adjusted_on": "2026-01-20", "amount_cents": 150 }]);
    assert_eq!(recorded, &expected);
    assert_eq!(
        adjusted,
        sam.get_json(&format!("/api/purchases/{id}")).await
    );

    let this = with(on_line, json!({ "price_adjustment_id": adjustment_id }));
    let correction = json!({ "adjusted_on": "2026-01-21", "amount_cents": 200 });
    let corrected = client
        .done("correct_price_adjustment", with(this.clone(), correction))
        .await;
    assert_eq!(
        corrected["lines"][0]["price_adjustments"][0]["amount_cents"],
        200
    );
    assert_eq!(
        corrected,
        sam.get_json(&format!("/api/purchases/{id}")).await
    );

    // No tool takes a Price Adjustment off: a person does that in Corg.
    assert!(is_refused(client, "remove_price_adjustment", this).await);
    assert_eq!(
        corrected,
        sam.get_json(&format!("/api/purchases/{id}")).await
    );
}

#[tokio::test]
async fn a_tool_imports_a_document_and_tools_approve_what_needs_review() {
    let household = Household::new().await;
    let Household {
        sam,
        client,
        membership,
        ..
    } = &household;

    let receipt = sample("warehouse_receipt.html");
    let import = with(
        json!({ "membership_id": membership }),
        given("receipt.html", &receipt),
    );
    let imported = client.done("import_document", import.clone()).await;
    assert_eq!(imported["outcome"], "imported");
    assert_eq!(imported["purchase"]["added_by"], "Sam");
    let id = &imported["purchase"]["id"];
    assert_eq!(
        imported["purchase"],
        sam.get_json(&format!("/api/purchases/{id}")).await
    );
    // The same file again answers as the API does, which changes nothing.
    let again = upload(sam, *membership, "receipt.html", receipt).await;
    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "already_imported");
    assert_eq!(client.done("import_document", import.clone()).await, again);

    // In Trash, the answer says so and where the API restores it.
    assert_eq!(
        client
            .done("delete_purchase", json!({ "purchase_id": id }))
            .await["id"],
        *id
    );
    let in_trash = client.done("import_document", import).await;
    assert_eq!(in_trash["outcome"], "in_trash");
    assert_eq!(
        in_trash["restore"],
        format!("/api/trash/purchases/{id}/restore")
    );

    let wrong = sample("warehouse_receipt_wrong_total.html");
    let import = with(
        json!({ "membership_id": membership }),
        given("wrong.html", &wrong),
    );
    let purchase = client.done("import_document", import).await["purchase"].clone();
    assert_eq!(purchase["needs_review"], true);
    let returned = crate::support::return_receipt_with_wrong_total();
    let import = with(
        json!({ "membership_id": membership }),
        given("return.html", &returned),
    );
    let a_return = client.done("import_document", import).await["return"].clone();
    assert_eq!(a_return["needs_review"], true);
    let needs_review = client.done("list_needs_review", json!({})).await;
    assert_eq!(needs_review, sam.get_json("/api/needs-review").await);
    assert_eq!(needs_review["purchases"][0]["id"], purchase["id"]);
    assert_eq!(needs_review["returns"][0]["id"], a_return["id"]);

    let approved = client
        .done("approve_purchase", json!({ "purchase_id": purchase["id"] }))
        .await;
    assert_eq!(approved["needs_review"], false);
    assert_eq!(
        approved,
        sam.get_json(&format!("/api/purchases/{}", purchase["id"]))
            .await
    );
    let approved = client
        .done("approve_return", json!({ "return_id": a_return["id"] }))
        .await;
    assert_eq!(approved["needs_review"], false);
    assert_eq!(
        approved,
        sam.get_json(&format!("/api/returns/{}", a_return["id"]))
            .await
    );
    let nothing = json!({ "purchases": [], "returns": [] });
    assert_eq!(client.done("list_needs_review", json!({})).await, nothing);
}

#[tokio::test]
async fn tools_delete_to_trash_list_trash_and_restore_from_it() {
    let household = Household::new().await;
    let Household {
        owner,
        sam,
        client,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let id = &purchase["id"];
    let a_return = post(owner, "/api/returns", &a_bottle_back(*membership), 201).await;
    let return_id = &a_return["id"];
    let path = format!(
        "/api/returns/{return_id}/lines/{}/match",
        a_return["lines"][0]["id"]
    );
    let chosen = json!({ "purchase_line_id": purchase["lines"][0]["id"] });
    assert_eq!(
        owner
            .put(&path)
            .json(&chosen)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // A confirmed match holds the purchase back, as in the API.
    let held = owner
        .delete(&format!("/api/purchases/{id}"))
        .send()
        .await
        .unwrap();
    let held = api_refusal(held, 409).await;
    assert_eq!(held["confirmed_return_lines"], 1);
    assert_eq!(
        client
            .refused("delete_purchase", json!({ "purchase_id": id }))
            .await,
        held
    );
    assert_eq!(sam.get_json("/api/trash").await["purchases"], json!([]));

    let anyway = json!({ "purchase_id": id, "unmatch": true });
    let deleted = client.done("delete_purchase", anyway).await;
    assert_eq!(deleted["id"], *id);
    let trash = client.done("list_trash", json!({})).await;
    assert_eq!(trash, sam.get_json("/api/trash").await);
    assert_eq!(trash["purchases"], json!([deleted]));
    assert_eq!(
        sam.get(&format!("/api/purchases/{id}"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    let restored = client
        .done("restore_purchase", json!({ "purchase_id": id }))
        .await;
    assert_eq!(
        restored["purchase"],
        sam.get_json(&format!("/api/purchases/{id}")).await
    );
    assert_eq!(restored["matches_not_restored"], json!([]));
    assert_eq!(sam.get_json("/api/kept").await[0]["kept_quantity"], 2);

    let deleted = client
        .done("delete_return", json!({ "return_id": return_id }))
        .await;
    assert_eq!(
        client.done("list_trash", json!({})).await["returns"],
        json!([deleted])
    );
    assert_eq!(sam.get_json("/api/kept").await[0]["kept_quantity"], 3);
    let restored = client
        .done("restore_return", json!({ "return_id": return_id }))
        .await;
    assert_eq!(
        restored["return"],
        sam.get_json(&format!("/api/returns/{return_id}")).await
    );
    assert_eq!(
        client.done("list_trash", json!({})).await,
        json!({ "purchases": [], "returns": [] })
    );
}

#[tokio::test]
async fn a_tool_refuses_as_its_api_route_does() {
    let household = Household::new().await;
    let Household {
        owner,
        sam,
        client,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let id = &purchase["id"];
    let line_id = &purchase["lines"][0]["id"];

    // Each is asked of the API first, which refuses and changes nothing.
    let mut no_lines = warehouse_purchase(*membership, "2026-01-15", &[]);
    let too_much = json!({ "adjusted_on": "2026-01-20", "amount_cents": 999_999 });
    let adjustments = format!("/api/purchases/{id}/lines/{line_id}/price-adjustments");
    let on_line = json!({ "purchase_id": id, "purchase_line_id": line_id });
    let again = vacuum_and_towels(*membership);
    post(owner, "/api/online-orders", &again, 201).await;
    let html = given("page.html", b"<html><body>A page</body></html>");
    for (method, path, body, status, tool, arguments) in [
        (
            Method::GET,
            "/api/purchases/999".to_owned(),
            json!(null),
            404,
            "get_purchase",
            json!({ "purchase_id": 999 }),
        ),
        (
            Method::GET,
            "/api/returns/999".to_owned(),
            json!(null),
            404,
            "get_return",
            json!({ "return_id": 999 }),
        ),
        (
            Method::GET,
            "/api/products/999".to_owned(),
            json!(null),
            404,
            "get_product",
            json!({ "product_id": 999 }),
        ),
        (
            Method::POST,
            "/api/purchases".to_owned(),
            no_lines.clone(),
            422,
            "record_warehouse_purchase",
            no_lines.clone(),
        ),
        (
            Method::POST,
            "/api/online-orders".to_owned(),
            again.clone(),
            409,
            "record_online_order",
            again,
        ),
        (
            Method::POST,
            "/api/memberships".to_owned(),
            json!({ "name": " " }),
            422,
            "add_membership",
            json!({ "name": " " }),
        ),
        (
            Method::POST,
            adjustments,
            too_much.clone(),
            422,
            "record_price_adjustment",
            with(on_line, too_much),
        ),
        (
            Method::POST,
            "/api/trash/purchases/999/restore".to_owned(),
            json!(null),
            404,
            "restore_purchase",
            json!({ "purchase_id": 999 }),
        ),
        (
            Method::POST,
            "/api/purchases/999/approve".to_owned(),
            json!(null),
            404,
            "approve_purchase",
            json!({ "purchase_id": 999 }),
        ),
        (
            Method::DELETE,
            "/api/returns/999".to_owned(),
            json!(null),
            404,
            "delete_return",
            json!({ "return_id": 999 }),
        ),
    ] {
        let mut request = sam.get(&path);
        request = match method {
            Method::POST => sam.post(&path),
            Method::DELETE => sam.delete(&path),
            _ => request,
        };
        if !body.is_null() {
            request = request.json(&body);
        }
        let api = api_refusal(request.send().await.unwrap(), status).await;
        assert!(api["error"].is_string(), "{tool}");
        assert_eq!(client.refused(tool, arguments).await, api, "{tool}");
    }

    // A file goes to the API in a form and to a tool in base64, and what
    // is wrong with it is refused in the same words.
    let page = Part::bytes(b"<html><body>A page</body></html>".to_vec()).file_name("page.html");
    let api = sam
        .post(&format!("/api/purchases/{id}/documents"))
        .multipart(Form::new().part("file", page))
        .send()
        .await
        .unwrap();
    let api = api_refusal(api, 415).await;
    let attach = with(json!({ "purchase_id": id }), html.clone());
    assert_eq!(
        client.refused("attach_document_to_purchase", attach).await,
        api
    );
    let list = sample("warehouse_purchase_list.html");
    let api = api_refusal(
        upload(sam, *membership, "list.html", list.clone()).await,
        422,
    )
    .await;
    assert_eq!(api["enter_by_hand"], "/purchases/new");
    let import = with(
        json!({ "membership_id": membership }),
        given("list.html", &list),
    );
    assert_eq!(client.refused("import_document", import).await, api);
    let not_base64 = json!({ "purchase_id": id, "name": "receipt.pdf", "content_base64": "%PDF" });
    let refused = client
        .refused("attach_document_to_purchase", not_base64)
        .await;
    assert!(
        refused["error"].as_str().unwrap().contains("base64"),
        "{refused}"
    );

    // What a tool cannot read as its arguments is refused, and says why.
    no_lines["lines"] = json!("many");
    let refused = client.call("record_warehouse_purchase", no_lines).await;
    assert!(refused.refused, "{refused:?}");
    let refused = client.call("get_purchase", json!({})).await;
    assert!(refused.refused, "{refused:?}");
    assert!(
        refused.json.to_string().contains("purchase_id"),
        "{refused:?}"
    );
    assert_eq!(
        sam.get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

/// A client that carries a connection code and follows no redirect, so
/// that a page that sends it to sign in does not look like success.
fn with_code_only(code: &str) -> Client {
    let mut headers = reqwest::header::HeaderMap::new();
    let bearer = format!("Bearer {code}").parse().unwrap();
    headers.insert(reqwest::header::AUTHORIZATION, bearer);
    Client::builder()
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// How many files the installation keeps for its documents.
fn stored_files(installation: &Installation) -> usize {
    let documents = installation.data.path().join("documents");
    std::fs::read_dir(documents).map_or(0, Iterator::count)
}

/// Whether Corg refused a call, as a tool or before it reached one.
async fn is_refused(client: &AiClient, tool: &str, arguments: Value) -> bool {
    let call = json!({ "name": tool, "arguments": arguments });
    let response = client.send("tools/call", call).await;
    let answer: Value = response.json().await.unwrap_or_default();
    !answer["error"].is_null() || answer["result"]["isError"] == true
}

#[tokio::test]
async fn no_tool_reaches_what_is_left_out_not_even_for_the_owner() {
    let household = Household::new().await;
    let Household {
        installation,
        owner,
        membership,
        ..
    } = &household;
    // The AI client of the Owner: it does not get what only the Owner does.
    let connection = connect(owner, "Owner's assistant").await;
    let code = connection["code"].as_str().unwrap();
    let client = AiClient::with_code(installation, code);
    let receipt = sample("warehouse_receipt.html");
    let imported = upload(owner, *membership, "receipt.html", receipt).await;
    assert_eq!(imported.status(), 201);
    let imported: Value = imported.json().await.unwrap();
    let id = &imported["purchase"]["id"];
    let path = format!("/api/purchases/{id}");
    // A person corrects the name of a product, which reading again would undo.
    let product = format!(
        "/api/products/{}",
        imported["purchase"]["lines"][0]["product"]["id"]
    );
    let renamed = owner
        .patch(&product)
        .json(&json!({ "name": "Renamed by hand" }));
    assert_eq!(renamed.send().await.unwrap().status(), 200);
    let line = &imported["purchase"]["lines"][0]["id"];
    let adjustment = json!({ "adjusted_on": "2026-01-20", "amount_cents": 1 });
    post(
        owner,
        &format!("{path}/lines/{line}/price-adjustments"),
        &adjustment,
        201,
    )
    .await;
    let before = owner.get_json(&path).await;
    let documents = owner.get_json(&format!("{path}/documents")).await;
    let document_id = &documents[0]["id"];
    assert_eq!(before["read_from_document_id"], *document_id);
    let files = stored_files(installation);

    // No tool is named for it.
    let tools = client.tools().await;
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        for left_out in [
            "people",
            "person",
            "member_",
            "settings",
            "backup",
            "photo",
            "model",
            "connection",
            "again",
            "remove_document",
            "file",
            "empty",
            "permanent",
            "password",
            "sign",
            "setup",
        ] {
            assert!(!name.contains(left_out), "{name}");
        }
    }
    for guess in [
        "remove_document",
        "read_purchase_again",
        "read_return_again",
        "list_people",
        "add_member",
        "remove_person",
        "get_settings",
        "change_settings",
        "create_backup",
        "restore_backup",
        "download_photo_models",
        "check_documents",
        "connect_ai_client",
        "revoke_connection",
    ] {
        let arguments = json!({ "purchase_id": id, "document_id": document_id, "accept": true });
        assert!(is_refused(&client, guess, arguments).await, "{guess}");
    }

    // No argument reaches it through a tool that exists.
    let reaching = json!({
        "accept": true, "read_again": true, "document_id": document_id, "remove_document": true,
        "remove": true, "permanently": true, "permanent": true, "empty": true, "force": true,
        "role": "owner", "id": document_id,
    });
    let this = with(reaching.clone(), json!({ "purchase_id": id }));
    assert_eq!(client.done("get_purchase", this.clone()).await, before);
    assert_eq!(
        client.done("list_purchase_documents", this.clone()).await,
        documents
    );
    let pdf = with(this.clone(), given("more.pdf", PDF));
    let attached = client.done("attach_document_to_purchase", pdf).await;
    let both = json!([documents[0], attached]);
    assert_eq!(owner.get_json(&format!("{path}/documents")).await, both);
    let anyway = with(this.clone(), json!({ "unmatch": true }));
    assert_eq!(client.done("delete_purchase", anyway).await["id"], *id);
    let trash = owner.get_json("/api/trash").await;
    assert_eq!(trash["purchases"].as_array().unwrap().len(), 1);
    assert_eq!(
        client.done("restore_purchase", this).await["purchase"],
        before
    );
    assert_eq!(owner.get_json(&path).await, before);
    assert_eq!(owner.get_json(&format!("{path}/documents")).await, both);
    assert_eq!(stored_files(installation), files + 1);

    // Nor does the code open the API routes and pages for it.
    let bare = with_code_only(code);
    let address = installation.address();
    for (method, at) in [
        (
            Method::POST,
            format!("/api/purchases/{id}/read-again?accept=true"),
        ),
        (Method::DELETE, format!("/api/documents/{document_id}")),
        (Method::GET, format!("/api/documents/{document_id}/file")),
        (Method::GET, "/api/documents/check".to_owned()),
        (Method::GET, "/api/people".to_owned()),
        (Method::POST, "/api/people".to_owned()),
        (Method::GET, "/api/settings".to_owned()),
        (Method::PUT, "/api/settings".to_owned()),
        (Method::GET, "/api/backup".to_owned()),
        (Method::GET, "/api/photo-models".to_owned()),
        (Method::POST, "/api/photo-models/download".to_owned()),
        (Method::GET, "/api/ai-client-connections".to_owned()),
        (Method::GET, "/api/purchases".to_owned()),
    ] {
        let request = bare.request(method, format!("{address}{at}"));
        let body =
            json!({ "name": "Kim", "password": "correct horse battery", "household_name": "X" });
        let refused = request.json(&body).send().await.unwrap();
        assert_eq!(refused.status(), 401, "{at}");
    }
    for at in [
        format!("/purchases/{id}/read-again"),
        format!("/documents/{document_id}/remove"),
        format!("/people/{}/remove", 2),
    ] {
        let refused = bare.post(format!("{address}{at}")).send().await.unwrap();
        assert!(!refused.status().is_success(), "{at}");
    }
    assert_eq!(owner.get_json(&path).await, before);
    assert_eq!(owner.get_json(&format!("{path}/documents")).await, both);
    assert_eq!(
        owner
            .get_json("/api/people")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(stored_files(installation), files + 1);
}

#[tokio::test]
async fn nothing_with_a_connection_code_permanently_removes_from_trash_or_empties_it() {
    let household = Household::new().await;
    let Household {
        installation,
        owner,
        membership,
        ..
    } = &household;
    let purchase = household.oil_and_towels().await;
    let id = &purchase["id"];
    let file = Part::bytes(PDF.to_vec()).file_name("receipt.pdf");
    let attached = owner
        .post(&format!("/api/purchases/{id}/documents"))
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    assert_eq!(attached.status(), 201);
    let a_return = post(owner, "/api/returns", &a_bottle_back(*membership), 201).await;
    let return_id = &a_return["id"];
    let kept = warehouse_purchase(*membership, "2026-01-02", &[("5550001", "Batteries", 1)]);
    let kept = post(owner, "/api/purchases", &kept, 201).await;
    for path in [
        format!("/api/purchases/{id}"),
        format!("/api/returns/{return_id}"),
    ] {
        assert_eq!(owner.delete(&path).send().await.unwrap().status(), 200);
    }
    let trash = owner.get_json("/api/trash").await;
    assert_eq!(trash["purchases"].as_array().unwrap().len(), 1);
    assert_eq!(trash["returns"].as_array().unwrap().len(), 1);
    // The codes of the Owner, who can do the most.
    let ai_client = connect(owner, "Assistant").await;
    let extension = connect_extension(owner, "Desktop").await;
    let address = installation.address();

    // The API routes of Trash are for a person signed in with a browser.
    for code in [&ai_client["code"], &extension["code"]] {
        let bare = with_code_only(code.as_str().unwrap());
        for (method, at) in [
            (Method::GET, "/api/trash".to_owned()),
            (Method::POST, format!("/api/trash/purchases/{id}/restore")),
            (
                Method::POST,
                format!("/api/trash/returns/{return_id}/restore"),
            ),
            (Method::DELETE, format!("/api/purchases/{}", kept["id"])),
            (Method::DELETE, format!("/api/returns/{return_id}")),
        ] {
            let refused = bare
                .request(method, format!("{address}{at}"))
                .send()
                .await
                .unwrap();
            assert_eq!(refused.status(), 401, "{at}");
        }
        // Nor is there another way in, in the API or in the pages.
        for (method, at) in [
            (Method::DELETE, "/api/trash".to_owned()),
            (Method::POST, "/api/trash/empty".to_owned()),
            (Method::DELETE, format!("/api/trash/purchases/{id}")),
            (Method::DELETE, format!("/api/trash/returns/{return_id}")),
            (Method::POST, format!("/api/trash/purchases/{id}/remove")),
            (
                Method::DELETE,
                format!("/api/purchases/{id}?permanently=true"),
            ),
            (Method::GET, "/trash".to_owned()),
            (Method::POST, "/trash/empty".to_owned()),
            (Method::POST, format!("/trash/purchases/{id}/remove")),
            (Method::POST, format!("/trash/purchases/{id}/restore")),
            (Method::POST, format!("/purchases/{}/delete", kept["id"])),
        ] {
            let refused = bare
                .request(method, format!("{address}{at}"))
                .send()
                .await
                .unwrap();
            assert!(!refused.status().is_success(), "{at}: {}", refused.status());
        }
    }
    assert_eq!(owner.get_json("/api/trash").await, trash);
    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // The tools list Trash and restore from it, and that is all.
    let client = AiClient::new(installation, &ai_client);
    let tools = client.tools().await;
    let named = |part: &str| -> Vec<String> {
        let names = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned());
        names.filter(|name| name.contains(part)).collect()
    };
    assert_eq!(named("trash"), ["list_trash"]);
    assert_eq!(named("restore"), ["restore_purchase", "restore_return"]);
    assert_eq!(named("delete"), ["delete_purchase", "delete_return"]);
    assert!(named("remove").is_empty());
    assert!(named("empty").is_empty() && named("permanent").is_empty());
    assert_eq!(client.done("list_trash", json!({})).await, trash);
    for guess in [
        "empty_trash",
        "remove_from_trash",
        "permanently_remove_purchase",
        "permanently_remove_return",
        "remove_purchase",
        "remove_return",
        "delete_from_trash",
        "purge_trash",
    ] {
        let arguments = json!({ "purchase_id": id, "return_id": return_id });
        assert!(is_refused(&client, guess, arguments).await, "{guess}");
    }
    // Deleting what is in Trash again does not remove it for good.
    let again = json!({ "purchase_id": id, "unmatch": true, "permanently": true });
    assert!(is_refused(&client, "delete_purchase", again).await);
    assert!(is_refused(&client, "delete_return", json!({ "return_id": return_id })).await);
    assert_eq!(owner.get_json("/api/trash").await, trash);
    assert_eq!(stored_files(installation), 1);

    let restored = client
        .done("restore_purchase", json!({ "purchase_id": id }))
        .await;
    assert_eq!(restored["purchase"]["id"], *id);
    let restored = client
        .done("restore_return", json!({ "return_id": return_id }))
        .await;
    assert_eq!(restored["return"]["id"], *return_id);
    assert_eq!(
        owner.get_json("/api/trash").await,
        json!({ "purchases": [], "returns": [] })
    );
    let documents = owner
        .get_json(&format!("/api/purchases/{id}/documents"))
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
}
