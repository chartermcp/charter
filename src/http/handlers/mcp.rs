//! `/mcp`: the MCP server over Streamable HTTP, for the caller the access token names.
//!
//! Requests are served one by one without MCP sessions, so every request builds its tools from
//! its own token and no session id can carry one caller's tools over to another.

use std::sync::Arc;

use laravel::axum::body::Body;
use laravel::prelude::*;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};

use crate::mcp::Charter;
use crate::support::tokens::Principal;

pub async fn handle(request: Request) -> laravel::Result<Response> {
    let charter = Charter::session(Principal::of(&request)?.clone()).await?;

    let service = StreamableHttpService::new(
        move || Ok(charter.clone()),
        Arc::new(NeverSessionManager::default()),
        config(),
    );
    let response = service.handle(request.into_http()).await;

    Ok(Response::from_http(response.map(Body::new)))
}

fn config() -> StreamableHttpServerConfig {
    // The Host allowlist stops DNS rebinding, but a rebound page has no bearer token to send...
    StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .disable_allowed_hosts()
}
