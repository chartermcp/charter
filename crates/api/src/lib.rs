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

use auth::AuthState;
use axum::extract::FromRef;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::{
    Router,
    routing::{get, post},
};
use db::Client;
use queue::Queue;
use validation::ErrorDocument;

mod context;
mod handlers;

#[derive(Clone)]
pub struct AppState {
    pub auth: AuthState,
    pub client: Client,
    pub queue: Queue,
    pub otel: otel::Otel,
}

impl AppState {
    /// Build the unified state from an already-constructed `AuthState` and an
    /// `Otel` handle. The DB client and queue handle are derived from the
    /// auth state's pool so every component shares a single connection pool.
    /// `otel` lets handlers emit metrics/spans without reaching for a global.
    pub fn new(auth: AuthState, otel: otel::Otel) -> Self {
        let pool = auth.pool.clone();
        Self {
            auth,
            client: Client::new(pool.clone()),
            queue: Queue::new(pool),
            otel,
        }
    }
}

// Lets handlers on the v1 router (which uses `State<AppState>`) use the
// `Principal` extractor and anything else parameterized on `AuthState`,
// without auth needing to know AppState exists.
impl FromRef<AppState> for AuthState {
    fn from_ref(state: &AppState) -> Self {
        state.auth.clone()
    }
}

/// Compose the base router with the auth subrouter mounted at `/api/auth` so
/// existing Snaapi clients can hit the same path they did against the Deno
/// binary, and `/v1/{resource}` for record reads.
pub fn router(state: AppState) -> Router {
    let v1 = Router::new()
        .route("/v1/{resource}", get(handlers::get::index))
        .route("/v1/{resource}", post(handlers::post::create))
        .route("/v1/{resource}/import", post(handlers::import::import))
        .route("/v1/{resource}/{id}", get(handlers::get::show))
        .layer(from_fn_with_state(
            state.clone(),
            handlers::middleware::resource_context,
        ))
        .with_state(state.clone());

    Router::new()
        .merge(v1)
        .nest("/api/auth", auth::router(state.auth))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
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
