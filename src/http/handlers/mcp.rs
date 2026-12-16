//! `/mcp`: the MCP server over Streamable HTTP, for the caller the access token names.
//!
//! Requests are served one by one without MCP sessions, so every request builds its tools from
//! its own token and no session id can carry one caller's tools over to another.

use std::sync::Arc;

use laravel::axum::body::Body;
use laravel::model::{Model, ModelNotFound};
use laravel::prelude::*;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};

use crate::http::middleware::unauthenticated;
use crate::mcp::Charter;
use crate::models::User;
use crate::support::tokens::Principal;

pub async fn handle(request: Request) -> laravel::Result<Response> {
    let charter = match Charter::session(Principal::of(&request)?.clone()).await {
        Ok(charter) => charter,
        Err(error) if is_missing_user(&error) => return Ok(unauthenticated("the token's user no longer exists")),
        Err(error) => return Err(error),
    };

    let service = StreamableHttpService::new(
        move || Ok(charter.clone()),
        Arc::new(NeverSessionManager::default()),
        config(),
    );
    let response = service.handle(request.into_http()).await;

    Ok(Response::from_http(response.map(Body::new)))
}

fn is_missing_user(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<ModelNotFound>()
        .is_some_and(|missing| missing.model == User::META.name)
}

fn config() -> StreamableHttpServerConfig {
    // The Host allowlist stops DNS rebinding, but a rebound page has no bearer token to send...
    StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .disable_allowed_hosts()
}
