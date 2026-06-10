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

use std::sync::Arc;

use auth::AuthState;
use axum::Router;
use axum::extract::FromRef;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use db::{Database, Pool};

mod audit;
mod error;
mod inputs;
mod install;
mod jsonapi;
mod middleware;
mod permissions;
mod resources;

pub use crate::install::InstallConfig;
pub use error::ApiError;
// Re-export the shared setup ready-flag so existing callers
// (`metadata::SetupState`) keep working; the type itself now lives in the
// `setup` crate alongside the gate middleware.
pub use setup::SetupState;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<dyn Database>,
    pub pool: Pool,
    pub setup: SetupState,
    pub auth: AuthState,
    pub install: InstallConfig,
}

// Required so middleware that hold `State<AppState>` can still use the
// `Principal` extractor, which is parameterized on `AuthState`.
impl FromRef<AppState> for AuthState {
    fn from_ref(state: &AppState) -> Self {
        state.auth.clone()
    }
}

// Lets the registry handlers (resources, permissions, and the merged `fields`
// crate) extract `State<Arc<dyn Database>>` — the backend-agnostic `db::Database`
// port their repositories are built on.
impl FromRef<AppState> for Arc<dyn Database> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(&state.db)
    }
}

// Lets the `webhooks`/`ledger` crates' handlers (and the `fields` audit writes)
// extract `State<Pool>` from our `AppState` when their routers are merged in
// below. These still talk to Postgres directly rather than through the port.
impl FromRef<AppState> for Pool {
    fn from_ref(state: &AppState) -> Self {
        state.pool.clone()
    }
}

// Lets the shared `setup::require_setup` gate pull the ready-flag out of our
// `AppState`.
impl FromRef<AppState> for SetupState {
    fn from_ref(state: &AppState) -> Self {
        state.setup.clone()
    }
}

/// Build a router exposing CRUD over the four registry resources, plus the
/// one-shot `/setup` install endpoint.
///
/// The registry routes are guarded by `require_setup` (503 `setup_required`
/// until installation completes) and `require_admin`. The `/setup` route is
/// mounted *outside* those layers — it must be reachable before setup is done
/// and is authenticated by a console-issued install JWT instead.
///
/// Routes:
///   - `/setup`           — POST (one-shot install; 409 once complete)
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
pub fn router(pool: Pool, setup: SetupState, auth: AuthState, install: InstallConfig) -> Router {
    // The registry repositories depend on the backend-agnostic `Database` port;
    // wrap the native sqlx pool in the `Postgres` backend to satisfy it. `pool`
    // is also kept on `AppState` for the parts not yet ported (ledger audit,
    // setup, and the merged `webhooks`/`ledger` routers).
    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    let state = AppState {
        db,
        pool,
        setup,
        auth,
        install,
    };

    // Registry routes: gated by setup + admin. Built as a sub-router so the
    // layers apply only to them, not to `/setup`.
    let registry = Router::new()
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
        .layer(from_fn_with_state(
            state.clone(),
            setup::require_setup::<AppState>,
        ))
        .layer(from_fn_with_state(state.clone(), middleware::require_admin));

    Router::new()
        .route("/setup", post(install::handler))
        .merge(registry)
        .with_state(state)
}
