//! Webhooks bounded context: domain types, the Postgres schema (as `const`s),
//! the admin CRUD HTTP API, and the queue delivery job — all in one
//! self-contained crate.
//!
//! Depends only on infrastructure crates (`db`, `queue`, `validation`,
//! `axum`), never on sibling domain crates. The schema is exposed as plain
//! `&str` consts ([`STATEMENTS`]); the crate never opens a database connection
//! itself — the composition root applies them, e.g.
//! `db::ensure_schema(&pool, &[webhooks::STATEMENTS])`.
//!
//! Mount the HTTP API with [`routes`]; the caller supplies the auth/setup
//! guards (this crate is unaware of them).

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

use axum::Router;
use axum::extract::FromRef;
use axum::routing::get;
use db::{Database, Pool};

mod error;
mod handlers;
mod inputs;
mod job;
mod repository;
mod schema;
mod types;

pub use error::Error;
pub use job::WebhookDeliveryJob;
pub use repository::Webhooks;
pub use schema::{DROP_STATEMENTS, INDEX, SCHEMA, STATEMENTS};
pub use types::{CreateWebhook, UpdateWebhook, WebhookRow};

/// JSON:API `type` and the URL collection segment for webhooks.
pub(crate) const TYPE_NAME: &str = "webhooks";

/// CRUD routes for `/webhooks` and `/webhooks/{id}`.
///
/// Generic over any router state that yields both the [`db::Database`] port
/// (used by every handler's repository) and a [`db::Pool`] (used by the mutating
/// handlers for the ledger audit). Intended to be merged under `/v1/metadata` by
/// a parent router that owns the admin/setup guards.
///
/// Routes:
///   - `/webhooks`        — GET (list), POST (create)
///   - `/webhooks/{id}`   — GET, PATCH, DELETE
pub fn routes<S>() -> Router<S>
where
    Pool: FromRef<S>,
    Arc<dyn Database>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/webhooks", get(handlers::index).post(handlers::store))
        .route(
            "/webhooks/{id}",
            get(handlers::show)
                .patch(handlers::update)
                .delete(handlers::destroy),
        )
}
