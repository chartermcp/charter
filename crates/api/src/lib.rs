#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::{Router, routing::get};
use db::{Client, Pool};
use queue::Queue;
use validation::ErrorDocument;

mod handlers;

#[derive(Clone)]
pub struct AppState {
    pub client: Client,
    pub queue: Queue,
}

/// Base router with routes that don't need application state.
///
/// Used by both `snaapi serve` (after `router_with_auth` is applied) and the
/// Cloudflare Worker target. Every 404 / 405 produced under this router is
/// rendered as a JSON:API `ErrorDocument` so API clients never get
/// `text/plain`.
pub fn router() -> Router {
    Router::new()
        .route("/", get(hello))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// `snaapi serve` builder.
///
/// Composes the base router with the auth subrouter mounted at `/api/auth` so
/// existing Snaapi clients can hit the same path they did against the Deno
/// binary, and `/v1/{resource}` for record reads.
pub fn router_with_auth(auth_state: auth::AuthState, pool: Pool) -> Router {
    let app_state = AppState {
        client: Client::new(pool.clone()),
        queue: Queue::new(pool),
    };
    let v1 = Router::new()
        .route("/v1/{resource}", get(handlers::get::list))
        .layer(from_fn_with_state(
            app_state.clone(),
            handlers::middleware::require_resource_exists,
        ))
        .with_state(app_state);

    Router::new()
        .route("/", get(hello))
        .merge(v1)
        .nest("/api/auth", auth::router(auth_state))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

async fn hello() -> &'static str {
    "Hello, World!"
}

/// JSON:API 404 for any unmatched route. Replaces axum's default `text/plain`
/// empty body.
async fn not_found() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
        "Not Found",
        "route not found",
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

/// JSON:API 405 for an unsupported HTTP method on an existing route.
async fn method_not_allowed() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::METHOD_NOT_ALLOWED,
        "METHOD_NOT_ALLOWED",
        "Method Not Allowed",
        "method not allowed",
    )
    .into_response_with(StatusCode::METHOD_NOT_ALLOWED)
}
