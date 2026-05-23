//! REST endpoints for managing the registry tables (`sn_resources`,
//! `sn_fields`, `sn_permissions`, `sn_webhooks`).
//!
//! Mount with [`router`], passing a `PgPool` and a [`SetupState`] seed.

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

use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use db::Pool;

mod error;
mod fields;
mod inputs;
mod jsonapi;
mod middleware;
mod permissions;
mod resources;
mod setup;
mod webhooks;

pub use error::ApiError;
pub use setup::SetupState;

#[derive(Clone)]
pub struct AppState {
    pub pool: Pool,
    pub setup: SetupState,
}

/// Build a router exposing CRUD over the four registry resources.
///
/// Every route is guarded by the `require_setup` middleware, which short-
/// circuits with a 503 `setup_required` error until the registry schema
/// has been created (normally by `snaapi serve` calling `ensure_schema()` at
/// startup).
///
/// Routes:
///   - `/resources`       — POST, GET (list)
///   - `/resources/:id`   — GET, PATCH, DELETE
///   - `/fields`          — POST, GET (list, supports `?resource_id=`)
///   - `/fields/:id`      — GET, PATCH, DELETE
///   - `/permissions`     — POST, GET (list, supports `?resource_id=`, `?role=`)
///   - `/permissions/:id` — GET, PATCH, DELETE
///   - `/webhooks`        — POST, GET (list)
///   - `/webhooks/:id`    — GET, PATCH, DELETE
pub fn router(pool: Pool, setup: SetupState) -> Router {
    let state = AppState { pool, setup };
    Router::new()
        .route("/resources", get(resources::list).post(resources::create))
        .route(
            "/resources/{id}",
            get(resources::get)
                .patch(resources::update)
                .delete(resources::delete),
        )
        .route("/fields", get(fields::list).post(fields::create))
        .route(
            "/fields/{id}",
            get(fields::get)
                .patch(fields::update)
                .delete(fields::delete),
        )
        .route(
            "/permissions",
            get(permissions::list).post(permissions::create),
        )
        .route(
            "/permissions/{id}",
            get(permissions::get)
                .patch(permissions::update)
                .delete(permissions::delete),
        )
        .route("/webhooks", get(webhooks::list).post(webhooks::create))
        .route(
            "/webhooks/{id}",
            get(webhooks::get)
                .patch(webhooks::update)
                .delete(webhooks::delete),
        )
        .layer(from_fn_with_state(state.clone(), middleware::require_setup))
        .with_state(state)
}
