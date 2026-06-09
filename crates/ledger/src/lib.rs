//! Ledger bounded context: a simple, append-only audit-record store, with two
//! feature-selected backends behind the [`Ledger`] port.
//!
//! - **`sqlx`** (default) — [`PostgresLedger`], a native sqlx/`PgPool` backend,
//!   plus the read-only HTTP surface ([`routes`]).
//! - **`cloudflare`** — [`CloudflareLedger`], a `tokio-postgres`-over-`worker::Socket`
//!   backend for Cloudflare Workers, built for `wasm32-unknown-unknown` with
//!   `--no-default-features --features cloudflare`.
//!
//! The two backends are mutually exclusive. The [`Ledger`] trait, the record
//! types ([`AppendRecord`]/[`LedgerRecord`]/[`Entity`]/…), [`Error`], and the
//! schema DDL consts compile for both targets; everything sqlx- or axum-specific
//! is gated behind the `sqlx` feature so it stays out of the wasm build.
//!
//! Writes go through [`Ledger::append`], which stores an immutable
//! [`AppendRecord`] (action + optional subject/object/scope/data/context) as a
//! [`LedgerRecord`], with flexible fields kept as jsonb. Records are never
//! updated or deleted. The read side is a deliberately small HTTP surface — a
//! paginated, filterable list and a single-record show, mounted via [`routes`];
//! there are no write endpoints.
//!
//! The schema is exposed as plain `&str` consts ([`STATEMENTS`]); the crate never
//! opens a connection itself — the composition root applies them, e.g.
//! `db::ensure_schema(&pool, &[ledger::STATEMENTS])`.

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

// The `sqlx` (native Postgres) and `cloudflare` (tokio-postgres on Workers)
// backends are mutually exclusive. `sqlx` is the default, so a naive
// `--features cloudflare` (without `--no-default-features`) would enable both and
// fail deep in the sqlx/`mio` tree — turn that into a clear message here instead.
#[cfg(all(feature = "sqlx", feature = "cloudflare"))]
compile_error!(
    "ledger: `sqlx` and `cloudflare` are mutually exclusive backends; \
     enable at most one (cloudflare requires --no-default-features)."
);

// Always compiled (wasm-safe): the `Ledger` port, its record/error types, and
// the schema DDL consts. This subset is what the `cloudflare` feature builds for
// `wasm32-unknown-unknown`.
mod error;
mod repository;
mod schema;

pub use error::{Error, Result};
pub use repository::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord};
pub use schema::{DROP_STATEMENTS, INDEXES, SCHEMA, STATEMENTS};

// Native (sqlx) Postgres backend + the read-only HTTP surface.
#[cfg(feature = "sqlx")]
mod handlers;
#[cfg(feature = "sqlx")]
mod postgres;
#[cfg(feature = "sqlx")]
pub use postgres::PostgresLedger;

// Cloudflare Workers (tokio-postgres) backend.
#[cfg(feature = "cloudflare")]
mod cloudflare;
#[cfg(feature = "cloudflare")]
pub use cloudflare::CloudflareLedger;

/// JSON:API `type` and the URL collection segment for ledger records.
#[cfg(feature = "sqlx")]
pub(crate) const TYPE_NAME: &str = "ledger";

/// Read-only routes for `/ledger` and `/ledger/{id}`.
///
/// Generic over any router state a [`kernel::Pool`] can be extracted from.
/// Intended to be merged under `/v1/metadata` by a parent router that owns the
/// admin/setup guards.
///
/// Routes (GET only — records are appended programmatically, never over HTTP):
///   - `/ledger` — list; paginated (`?_limit=`, `?_offset=`) and filterable
///     (`?action=`, `?subject_type=`, `?subject_id=`)
///   - `/ledger/{id}` — show one record
#[cfg(feature = "sqlx")]
pub fn routes<S>() -> axum::Router<S>
where
    kernel::Pool: axum::extract::FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    use axum::routing::get;

    axum::Router::new()
        .route("/ledger", get(handlers::index))
        .route("/ledger/{id}", get(handlers::show))
}
