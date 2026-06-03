//! REST endpoints for managing the registry tables (`resources`,
//! `fields`, `permissions`, `webhooks`) and reading the audit `ledger`.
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

use auth::AuthState;
use axum::Router;
use axum::extract::FromRef;
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use db::Pool;

mod audit;
mod error;
mod inputs;
mod jsonapi;
mod middleware;
mod permissions;
mod resources;
mod setup;

pub use crate::setup::SetupState;
pub use error::ApiError;

#[derive(Clone)]
pub struct AppState {
    pub pool: Pool,
    pub setup: SetupState,
    pub auth: AuthState,
}

// Required so middleware that hold `State<AppState>` can still use the
// `Principal` extractor, which is parameterized on `AuthState`.
impl FromRef<AppState> for AuthState {
    fn from_ref(state: &AppState) -> Self {
        state.auth.clone()
    }
}

// Lets the `webhooks` crate's handlers extract `State<Pool>` from our
// `AppState` when its router is merged in below.
impl FromRef<AppState> for Pool {
    fn from_ref(state: &AppState) -> Self {
        state.pool.clone()
    }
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
///   - `/ledger`          — GET (list; filters `?action=`, `?subject_type=`,
///     `?subject_id=`, and `?_limit=`/`?_offset=` pagination)
///   - `/ledger/:id`      — GET (no writes; records are appended in-process)
pub fn router(pool: Pool, setup: SetupState, auth: AuthState) -> Router {
    let state = AppState { pool, setup, auth };
    Router::new()
        .route("/resources", get(resources::list).post(resources::create))
        .route(
            "/resources/{id}",
            get(resources::get)
                .patch(resources::update)
                .delete(resources::delete),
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
        .merge(fields::routes::<AppState>())
        .merge(webhooks::routes::<AppState>())
        .merge(ledger::routes::<AppState>())
        .layer(from_fn_with_state(state.clone(), middleware::require_setup))
        .layer(from_fn_with_state(state.clone(), middleware::require_admin))
        .with_state(state)
}
