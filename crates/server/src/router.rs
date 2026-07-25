//! Route assembly: wires the dynamic data-plane handlers behind the
//! `resource_context` middleware, the `/api/auth/*` authentication surface, the
//! ungated liveness/readiness probes (`/healthz`, `/readyz`), the ungated
//! one-shot `POST /v1/metadata/setup` install endpoint, and the gated read-only
//! `ledger` plane.
//!
//! Gating mirrors `crates/api/src/lib.rs`:
//!   - the data plane (`/v1/{resource}`) + auth surface (`/api/auth/*`) are
//!     closed with `503 setup_required` until the instance is installed
//!     ([`require_setup`]);
//!   - the `ledger` plane (and, via [`registry_router`], the `/v1/metadata`
//!     registry CRUD) additionally require the admin role ([`require_admin`]);
//!   - `POST /v1/metadata/setup` is ungated — it's what performs the install.
//!
//! Each `/v1/{resource}` route also carries the [`resource_context`] middleware,
//! which resolves the resource + the caller's role-scoped permission (falling
//! back to anonymous) before the handler runs.
//!
//! The registry CRUD (`handlers::metadata::router`) is *not* mounted here:
//! `server::metadata_router` ships ungated by design (so `api` can gate it with
//! its own middleware), and the server binary/tests mount the pre-gated
//! [`crate::registry_router`] on top of this router, honoring `--no-metadata`.
//!
//! [`resource_context`]: crate::middleware::resource_context::resource_context
//! [`require_setup`]: crate::middleware::require_setup::require_setup
//! [`require_admin`]: crate::middleware::require_admin::require_admin

use axum::Router;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post, put};
use validation::ErrorDocument;

use crate::handlers::{auth, health, install, records};
use crate::middleware::require_admin::require_admin;
use crate::middleware::require_setup::require_setup;
use crate::middleware::resource_context::resource_context;
use crate::state::AppState;

/// Assemble the core application router.
///
/// Wires the `/v1` data plane + `/api/auth/*` auth surface (both gated by
/// `require_setup`), the ungated `POST /v1/metadata/setup` install endpoint, and
/// the admin-gated read-only `ledger` plane.
pub fn router(state: AppState) -> Router {
    let v1 = Router::new()
        .route("/v1/{resource}", get(records::index))
        .route("/v1/{resource}", post(records::store))
        .route("/v1/{resource}/import", post(records::import))
        .route("/v1/{resource}/{id}", get(records::show))
        .route("/v1/{resource}/{id}", put(records::replace))
        .route("/v1/{resource}/{id}", patch(records::update))
        .route("/v1/{resource}/{id}", delete(records::destroy))
        .layer(from_fn_with_state(state.clone(), resource_context))
        .with_state(state.clone());

    // The data plane and auth surface stay closed (503 `setup_required`) until
    // the instance is installed.
    let data_plane = Router::new()
        .merge(v1)
        .nest("/api/auth", auth::router().with_state(state.clone()))
        .layer(from_fn_with_state(state.clone(), require_setup));

    // Health probes sit outside the setup gate (and every auth/resource layer)
    // so liveness/readiness checks answer before the first user is created.
    Router::new()
        .merge(health::router(state.clone()))
        .merge(data_plane)
        .nest("/v1/metadata", metadata_subtree(state))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// JSON:API 404 for any unmatched route, replacing axum's default empty
/// `text/plain` body. Mirrors `crates/api/src/lib.rs`.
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

/// The part of `/v1/metadata` this router owns: the ungated one-shot `/setup`
/// install endpoint plus the admin-gated read-only `ledger` routes. Mirrors the
/// `api::metadata_router` split (registry CRUD lives in [`crate::registry_router`]).
fn metadata_subtree(state: AppState) -> Router {
    let gated = ledger::routes::<AppState>()
        .layer(from_fn_with_state(state.clone(), require_setup))
        .layer(from_fn_with_state(state.clone(), require_admin));

    Router::new()
        .route("/setup", post(install::handler))
        .merge(gated)
        .with_state(state)
}
