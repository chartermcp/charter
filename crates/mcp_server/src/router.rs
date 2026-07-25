//! The HTTP mount for the MCP server.
//!
//! Kept here rather than in the `server` crate so `rmcp` stays an implementation
//! detail of this crate, the same way `docs::router` hides its renderer.

use std::sync::Arc;

use axum::Router;
use db::Database;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};

use crate::DatabaseService;

/// Build the router exposing the tool surface at `/mcp`.
///
/// Streamable HTTP is the transport MCP clients (Claude Code, the MCP Inspector)
/// speak over plain HTTP. A fresh [`DatabaseService`] is built per session; they
/// all share the one connection pool.
pub fn router(db: Arc<dyn Database>) -> Router {
    // The default config only accepts `Host: localhost | 127.0.0.1 | ::1`, which
    // is rmcp's guard against DNS rebinding attacks on locally-bound servers.
    // Anything reachable under a real hostname has to widen that with
    // `.with_allowed_hosts([..])` — bind address alone is not enough.
    let config = StreamableHttpServerConfig::default();
    let service = StreamableHttpService::new(
        move || Ok(DatabaseService::new(Arc::clone(&db))),
        Arc::new(LocalSessionManager::default()),
        config,
    );

    Router::new().nest_service("/mcp", service)
}
