//! Placeholder handler for routes that are wired up but not yet built.
//!
//! Mount this on a route to reserve its path and method while the real
//! implementation is pending. It answers a JSON:API 501 so callers get a
//! structured error (and a clear signal) instead of a 404 that looks like the
//! route doesn't exist.

use axum::http::StatusCode;
use axum::response::IntoResponse;
use validation::ErrorDocument;

/// JSON:API 501 for a route that exists but isn't implemented yet.
///
/// `async` with no `await` is deliberate: axum's `Handler` impl is for
/// future-returning fns, so this must stay `async` to be droppable straight
/// into a route (`get(handlers::not_implemented::handler)`).
#[allow(clippy::unused_async)]
pub(crate) async fn handler() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::NOT_IMPLEMENTED,
        "NOT_IMPLEMENTED",
        "Not Implemented",
        "this endpoint is not implemented yet",
    )
    .into_response_with(StatusCode::NOT_IMPLEMENTED)
}
