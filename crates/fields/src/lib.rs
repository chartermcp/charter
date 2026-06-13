//! Fields admin surface: the Postgres schema (as `const`s) and the CRUD HTTP API.
//!
//! Persistence is the [`db::Fields`] repository over the [`db::Database`] port;
//! this crate is the HTTP + schema layer on top of it. The schema is exposed as
//! plain `&str` consts ([`STATEMENTS`]); the crate never opens a database
//! connection itself — the composition root applies them, e.g.
//! `db::ensure_schema(&pool, &[fields::STATEMENTS])`.
//!
//! Mount the HTTP API with [`routes`]; the caller supplies the auth/setup
//! guards (this crate is unaware of them) and a [`FieldService`] via router
//! state (built from the [`db::Database`] + [`ledger::Ledger`] ports).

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
use axum::extract::FromRef;
use axum::routing::get;

mod error;
mod handlers;
mod inputs;
mod schema;
mod service;

pub use error::Error;
pub use schema::{DROP_STATEMENTS, INDEX, SCHEMA, STATEMENTS};
pub use service::FieldService;

/// JSON:API `type` and the URL collection segment for fields.
pub(crate) const TYPE_NAME: &str = "fields";

/// JSON:API `type` of the parent resource (used in the `resource` relationship).
pub(crate) const RESOURCE_TYPE: &str = "resources";

/// CRUD routes for `/fields` and `/fields/{id}`.
///
/// Generic over any router state that yields a [`FieldService`] — the use-case
/// layer every handler calls (it composes the [`db::Database`] and
/// [`ledger::Ledger`] ports internally). Intended to be merged under
/// `/v1/metadata` by a parent router that owns the admin/setup guards.
///
/// Routes:
///   - `/fields`        — GET (list, supports `?resource_id=`), POST (create)
///   - `/fields/{id}`   — GET, PATCH, DELETE
pub fn routes<S>() -> Router<S>
where
    FieldService: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/fields", get(handlers::index).post(handlers::store))
        .route(
            "/fields/{id}",
            get(handlers::show)
                .patch(handlers::update)
                .delete(handlers::destroy),
        )
}
