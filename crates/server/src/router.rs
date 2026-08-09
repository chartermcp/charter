//! Assembles the routes: the `/v1/{resource}` handlers behind
//! [`resource_context`], the `/api/auth` and `/api/admin` surfaces, the health
//! probes, and the read-only ledger behind [`require_admin`].
//!
//! Registry CRUD is not mounted here — `server::metadata_router` ships ungated
//! so callers can add their own gate, which [`crate::registry_router`] does.
//!
//! [`resource_context`]: crate::middleware::resource_context::resource_context
//! [`require_admin`]: crate::middleware::require_admin::require_admin

use axum::Router;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post, put};
use validation::ErrorDocument;

use crate::handlers::{admin, auth, health, records};
use crate::middleware::require_admin::require_admin;
use crate::middleware::resource_context::resource_context;
use crate::state::AppState;

/// Assemble the core application router (see module docs for the gating rules).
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

    let data_plane = Router::new()
        .merge(v1)
        .nest("/api/auth", auth::router().with_state(state.clone()));

    // The control plane's own surface. Each route carries its own gate rather
    // than sharing a layer with the data plane, and `dev-token` is present only
    // when a dev issuer exists to sign for it.
    let control_plane = admin::router(&state).with_state(state.clone());

    // Health probes sit outside every auth/resource layer.
    Router::new()
        .merge(health::router(state.clone()))
        .merge(data_plane)
        .nest("/api/admin", control_plane)
        .nest("/v1/metadata", metadata_subtree(state))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// JSON:API 404, replacing axum's default empty `text/plain` body.
async fn not_found() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
        "Not Found",
        "route not found",
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

/// JSON:API 405 for an unsupported method on an existing route.
async fn method_not_allowed() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::METHOD_NOT_ALLOWED,
        "METHOD_NOT_ALLOWED",
        "Method Not Allowed",
        "method not allowed",
    )
    .into_response_with(StatusCode::METHOD_NOT_ALLOWED)
}

/// The admin-gated read-only `ledger` routes under `/v1/metadata`; registry
/// CRUD lives in [`crate::registry_router`].
fn metadata_subtree(state: AppState) -> Router {
    ledger::routes::<AppState>()
        .layer(from_fn_with_state(state.clone(), require_admin))
        .with_state(state)
}
