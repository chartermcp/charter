//! `web` — the unified HTTP surface. Hosts the dynamic, schema-driven data
//! plane (`/v1/{resource}` + `/import`, ported from the former `api` crate) and
//! the static registry plane (`/v1/metadata/*`, ported from `metadata`), all
//! behind thin `handler → service → repository` layering.
//!
//! The `docs` crate is intentionally *not* part of this crate; `serve.rs`
//! merges `docs::router(...)` alongside [`router`].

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
use axum::{
    Router,
    routing::{delete, get, patch, post, put},
};
use validation::ErrorDocument;

mod context;
mod error;
mod handlers;
mod http;
pub mod jobs;
mod middleware;
mod services;
mod state;

pub use crate::services::auth::config::AuthConfig;
pub use crate::services::auth::oauth::{OAuthProviders, Provider, ProviderConfig};
pub use crate::services::auth::state::AuthState;
pub use crate::services::auth::tokens;
pub use crate::services::install::InstallConfig;
pub use error::ApiError;
// Re-export the shared setup ready-flag so top-level callers (`serve.rs`, the
// integration harness) can seed the gate without depending on the `setup` crate
// directly.
pub use setup::SetupState;
pub use state::AppState;

/// Per-router toggles that [`router_with`] consumes to decide which optional
/// features get mounted. Defaults match the env-var behavior in production, so
/// plain test code keeps working without changes.
#[derive(Debug, Clone, Copy)]
pub struct RouterOptions {
    /// Mounts `/openapi.json` and `/openapi.yaml`.
    pub openapi_enabled: bool,
}

impl Default for RouterOptions {
    fn default() -> Self {
        Self {
            openapi_enabled: !handlers::openapi::disabled_from_env(),
        }
    }
}

/// Build the full application router with default (env-driven) options.
pub fn router(state: AppState) -> Router {
    router_with(state, RouterOptions::default())
}

/// Explicit-options variant of [`router`]. Prefer this when one of the optional
/// sub-routers needs to be toggled independently of env vars (e.g. tests).
pub fn router_with(state: AppState, options: RouterOptions) -> Router {
    // Dynamic data plane. Each route carries the `resource_context` middleware,
    // which resolves the resource + role-scoped permission before the handler.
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
            middleware::resource_context::resource_context,
        ))
        .with_state(state.clone());

    // The data plane and auth surface stay closed (503 `setup_required`) until
    // the instance is installed. Health and OpenAPI are intentionally outside
    // the gate so probes and docs work pre-setup.
    let data_plane = Router::new()
        .merge(v1)
        .nest(
            "/api/auth",
            handlers::auth::router().with_state(state.clone()),
        )
        .layer(from_fn_with_state(
            state.clone(),
            setup::require_setup::<AppState>,
        ));

    let mut root = Router::new()
        .merge(handlers::health::router(state.clone()))
        .merge(data_plane)
        .nest("/v1/metadata", metadata_router(state.clone()));

    if options.openapi_enabled {
        root = root.merge(handlers::openapi::router(state));
    }

    root.fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// The `/v1/metadata` subtree: registry CRUD + merged `fields`/`webhooks`/
/// `ledger` routers (gated by `require_setup` + `require_admin`), plus the
/// ungated one-shot `/setup` install endpoint.
fn metadata_router(state: AppState) -> Router {
    let registry = Router::new()
        .route(
            "/resources",
            get(handlers::registry::resources::list).post(handlers::registry::resources::create),
        )
        .route(
            "/resources/{id}",
            get(handlers::registry::resources::get)
                .patch(handlers::registry::resources::update)
                .delete(handlers::registry::resources::delete),
        )
        .route(
            "/permissions",
            get(handlers::registry::permissions::list)
                .post(handlers::registry::permissions::create),
        )
        .route(
            "/permissions/{id}",
            get(handlers::registry::permissions::get)
                .patch(handlers::registry::permissions::update)
                .delete(handlers::registry::permissions::delete),
        )
        .route(
            "/fields",
            get(handlers::registry::fields::list).post(handlers::registry::fields::create),
        )
        .route(
            "/fields/{id}",
            get(handlers::registry::fields::get)
                .patch(handlers::registry::fields::update)
                .delete(handlers::registry::fields::delete),
        )
        .route(
            "/webhooks",
            get(handlers::registry::webhooks::list).post(handlers::registry::webhooks::create),
        )
        .route(
            "/webhooks/{id}",
            get(handlers::registry::webhooks::get)
                .patch(handlers::registry::webhooks::update)
                .delete(handlers::registry::webhooks::delete),
        )
        .merge(ledger::routes::<AppState>())
        .layer(from_fn_with_state(
            state.clone(),
            setup::require_setup::<AppState>,
        ))
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_admin::require_admin,
        ));

    Router::new()
        .route("/setup", post(handlers::install::handler))
        .merge(registry)
        .with_state(state)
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
