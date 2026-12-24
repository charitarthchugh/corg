//! The MCP server at `/mcp`: an AI client works with the household's
//! purchases and returns through tools, as the person who connected it.
//! Each tool does what an API route does for a Member, through the same
//! method of [`Corg`], and answers with the same JSON (ADR 0008).

mod tools;

use std::sync::Arc;

use axum::{
    Router,
    extract::{Request, State},
    http::header::WWW_AUTHENTICATE,
    http::{HeaderMap, HeaderValue, StatusCode, header::HOST, header::ORIGIN},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};

use super::{api::ApiError, session::connection_code};
use crate::{
    app::{Corg, Error, connections::Kind, documents::MAX_DOCUMENT_BYTES},
    db::person,
};

/// The person an AI client acts as: its request carried their connection
/// code. A tool that records who did something reads it from the request.
#[derive(Clone)]
struct ConnectedAs(person::Model);

/// Serves `/mcp` over MCP's Streamable HTTP transport. Every request stands
/// alone: Corg keeps no session and sends nothing that was not asked for.
pub fn router<S: Clone + Send + Sync + 'static>(corg: Corg) -> Router<S> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        // A household reaches Corg under a name of its own choosing, and
        // a request does nothing without a connection code.
        .disable_allowed_hosts()
        // A document travels in a request as base64, which is a third
        // longer than the document.
        .with_max_request_body_bytes(MAX_DOCUMENT_BYTES / 3 * 4 + 64 * 1024);
    let tools = tools::Tools::new(corg.clone());
    let service = StreamableHttpService::new(
        move || Ok(tools.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(corg, connected))
}

/// Lets a request through to the tools only with the connection code of
/// an AI client, and remembers who it is for.
async fn connected(State(corg): State<Corg>, mut request: Request, next: Next) -> Response {
    if !from_own_pages_or_no_page(request.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let person = match connection_code(request.headers()) {
        Some(code) => corg.connected_person(Kind::AiClient, code).await,
        None => Err(Error::NotConnected(Kind::AiClient)),
    };
    match person {
        Ok(person) => {
            request.extensions_mut().insert(ConnectedAs(person));
            next.run(request).await
        }
        Err(error) => {
            let mut response = ApiError::from(error).into_response();
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            response
        }
    }
}

/// Whether a request names no page that sent it, or a page of this
/// installation. MCP has a server refuse a request with any other
/// `Origin`: a page of another site has no business here.
fn from_own_pages_or_no_page(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN) else {
        return true;
    };
    let origin = origin.to_str().ok();
    let authority = origin.and_then(|origin| origin.split_once("://"));
    let host = headers.get(HOST).and_then(|host| host.to_str().ok());
    matches!((authority, host), (Some((_, authority)), Some(host)) if authority.eq_ignore_ascii_case(host))
}
