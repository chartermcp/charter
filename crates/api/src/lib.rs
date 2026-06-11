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
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::{
    Router,
    routing::{delete, get, patch, post, put},
};
use std::sync::Arc;

use db::{Database, Ledger};
use queue::Queue;
use validation::ErrorDocument;

mod context;
mod handlers;

// Re-export so top-level callers (e.g. the Cloudflare `worker` crate) can seed
// the setup gate without depending on the `setup` crate directly. Also brings
// `SetupState` into scope for the `AppState` field and `FromRef` impls below.
pub use setup::SetupState;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<dyn Database>,
    pub ledger: Arc<dyn Ledger>,
    pub queue: Arc<dyn Queue>,
    pub auth: AuthState,
}

impl AppState {
    pub fn new(
        db: Arc<dyn Database>,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
        auth: AuthState,
    ) -> Self {
        Self {
            db,
            ledger,
            queue,
            auth,
        }
    }
}

/// Per-router toggles that `router_with` consumes to decide which optional
/// features get mounted.
///
/// Defaults match the env-var behavior in production (`router(state)`), so
/// plain test code keeps working without changes.
#[derive(Debug, Clone, Copy)]
pub struct RouterOptions {
    /// Mounts `/openapi.json` and `/openapi.yaml`. Production callers
    /// usually pass [`handlers::openapi::disabled_from_env`] here; tests
    /// flip this off without touching process env.
    pub openapi_enabled: bool,
}

impl Default for RouterOptions {
    fn default() -> Self {
        Self {
            openapi_enabled: !handlers::openapi::disabled_from_env(),
        }
    }
}

/// Compose the base router with the auth subrouter mounted at `/api/auth` so
/// existing Snaapi clients can hit the same path they did against the Deno
/// binary, and `/v1/{resource}` for record reads.
///
/// Defaults to the env-var-driven options; see [`router_with`] when a caller
/// needs to override (e.g. integration tests toggling the `OpenAPI` endpoints).
pub fn router(state: AppState) -> Router {
    router_with(state, RouterOptions::default())
}

/// Explicit-options variant of [`router`]. Prefer this when one of the
/// optional sub-routers needs to be toggled independently of env vars.
pub fn router_with(state: AppState, options: RouterOptions) -> Router {
    let v1 = Router::new()
        .route("/v1/{resource}", get(handlers::resources::index))
        .route("/v1/{resource}", post(handlers::resources::store))
        .route("/v1/{resource}/import", post(handlers::resources::import))
        .route("/v1/{resource}/{id}", get(handlers::resources::show))
        .route("/v1/{resource}/{id}", put(handlers::resources::replace))
        .route("/v1/{resource}/{id}", patch(handlers::resources::update))
        .route("/v1/{resource}/{id}", delete(handlers::resources::destroy))
        .layer(from_fn_with_state(
            state.clone(),
            handlers::middleware::resource_context,
        ))
        .with_state(state.clone());

    // The data plane and the auth surface stay closed (503 `setup_required`)
    // until the instance is installed. Health and OpenAPI are intentionally
    // left outside the gate so probes and docs work pre-setup.
    let gated = Router::new()
        .merge(v1)
        .route("/api/auth/sign-up/email", post(handlers::auth::signup))
        .route("/api/auth/sign-in/email", post(handlers::auth::signin))
        .route("/api/auth/sign-out", post(handlers::auth::signout))
        .route("/api/auth/get-session", get(handlers::auth::session))
        .route(
            "/api/auth/change-password",
            post(handlers::auth::change_password),
        )
        // bearer / api-key
        .route(
            "/api/auth/api-key",
            post(handlers::auth::create_api_key).get(handlers::auth::list_api_keys),
        )
        .route(
            "/api/auth/api-key/{id}",
            delete(handlers::auth::revoke_api_key),
        )
        .route("/api/auth/whoami", get(handlers::auth::whoami))
        .route("/api/auth/token", post(handlers::auth::token))
        // oauth routes
        .route(
            "/oauth/{provider}/authorize",
            get(handlers::oauth::authorize),
        )
        .route("/oauth/{provider}/callback", get(handlers::oauth::callback));

    let mut root = Router::new()
        .merge(handlers::health::router(state.clone()))
        .merge(gated);

    if options.openapi_enabled {
        root = root.merge(handlers::openapi::router(state));
    }

    root.fallback(not_found)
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
