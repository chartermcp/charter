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
mod providers;
mod services;
mod state;

pub use crate::services::auth::tokens;
// The auth config + OAuth provider types are now owned by `server` (US-003, D2)
// and re-exported here so `api::AuthConfig` / `api::OAuthProviders` /
// `api::ProviderConfig` / `api::Provider` continue to resolve.
pub use crate::services::install::{InstallConfig, is_installed};
pub use error::ApiError;
pub use server::{AuthConfig, OAuthProviders, Provider, ProviderConfig};
pub use state::{AppState, Backends};

/// Build the full application router.
pub fn router(state: AppState) -> Router {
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
    // the instance is installed. Health is intentionally outside the gate so
    // probes work pre-setup, as are the `OpenAPI` endpoints the `server` crate
    // merges alongside this router.
    let data_plane = Router::new()
        .merge(v1)
        .nest(
            "/api/auth",
            handlers::auth::router().with_state(state.clone()),
        )
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_setup::require_setup,
        ));

    Router::new()
        .merge(handlers::health::router(state.clone()))
        .merge(data_plane)
        .nest("/v1/metadata", metadata_router(state.clone()))
        .merge(registry_router(state))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// The registry CRUD half of `/v1/metadata`, which lives in the `server` crate.
///
/// `server::metadata_router` ships ungated by design — it has no auth stack —
/// so this is where the guards get applied, exactly as they are for the
/// `ledger` routes below. It owns its full paths, hence `.merge` rather than
/// the `.nest` used for the routes this crate still defines.
fn registry_router(state: AppState) -> Router {
    server::metadata_router(server::AppState::new(state.pool()))
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_setup::require_setup,
        ))
        .layer(from_fn_with_state(
            state,
            middleware::require_admin::require_admin,
        ))
}

/// The part of the `/v1/metadata` subtree this crate still owns: the merged
/// read-only `ledger` router (gated by `require_setup` + `require_admin`), plus
/// the ungated one-shot `/setup` install endpoint.
///
/// The registry CRUD moved to `server` — see [`registry_router`].
fn metadata_router(state: AppState) -> Router {
    let gated = ledger::routes::<AppState>()
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_setup::require_setup,
        ))
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_admin::require_admin,
        ));

    Router::new()
        .route("/setup", post(handlers::install::handler))
        .merge(gated)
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
