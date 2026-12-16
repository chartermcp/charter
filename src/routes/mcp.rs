use laravel::prelude::*;

use crate::http::handlers::mcp;
use crate::http::middleware::authenticate_token;

/// The MCP server over Streamable HTTP, for callers with an access token.
pub fn routes(route: &mut Router) {
    route.any("/mcp", mcp::handle).middleware(authenticate_token);
}
