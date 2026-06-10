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

//! Data-access layer: the [`Database`] port and its two feature-selected backends.
//!
//! - **`sqlx`** (default) — [`Postgres`], a native sqlx/`PgPool` backend, plus the
//!   schema [`Manager`], the bounded-context repositories, and `connect_from_env`.
//! - **`cloudflare`** — [`Cloudflare`], a `tokio-postgres`-over-`worker::Socket`
//!   backend for Cloudflare Workers, built for `wasm32-unknown-unknown` with
//!   `--no-default-features --features cloudflare`.
//!
//! The two backends are mutually exclusive. The [`Database`] trait, [`Record`],
//! [`DatabaseError`], [`safe_table_name`], and the query AST compile for both
//! targets; everything sqlx-specific (the repositories, schema, and the bounded
//! contexts re-exported here) is gated behind the `sqlx` feature so it stays out
//! of the wasm build.

// The `sqlx` (native Postgres) and `cloudflare` (tokio-postgres on Workers)
// backends are mutually exclusive. `sqlx` is the default, so a naive
// `--features cloudflare` (without `--no-default-features`) would enable both and
// fail deep in the sqlx/`mio` tree — turn that into a clear message here instead.
#[cfg(all(feature = "sqlx", feature = "cloudflare"))]
compile_error!(
    "db: `sqlx` and `cloudflare` are mutually exclusive backends; \
     enable at most one (cloudflare requires --no-default-features)."
);

// Always compiled (wasm-safe): the `Database` port, its row/error types, the
// table-name guard, and the query AST. This subset is what the `cloudflare`
// feature builds for `wasm32-unknown-unknown`.
mod database;
mod error;
mod name;
mod record;

pub use database::{Database, DatabaseExt};
pub use error::{DatabaseError, DatabaseResult};
pub use name::safe_table_name;
pub use record::Record;
// Re-exported straight from the wasm-safe `shared` crate (not via the sqlx-only
// `query` module) so the query AST is available in both builds.
pub use shared::query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
};

// Native (sqlx) Postgres backend.
#[cfg(feature = "sqlx")]
mod postgres;
#[cfg(feature = "sqlx")]
pub use postgres::Postgres;

// Cloudflare Workers (tokio-postgres) backend + its query planner.
#[cfg(feature = "cloudflare")]
mod cloudflare;
#[cfg(feature = "cloudflare")]
mod plan;
#[cfg(feature = "cloudflare")]
pub use cloudflare::Cloudflare;

// Native-only: schema management, the sqlx query builder, and the bounded-context
// repositories/re-exports. All require sqlx + the Postgres `kernel`, so they're
// gated out of the wasm build.
#[cfg(feature = "sqlx")]
pub mod auth;
#[cfg(feature = "sqlx")]
mod imports;
#[cfg(feature = "sqlx")]
mod manager;
#[cfg(feature = "sqlx")]
mod permissions;
#[cfg(feature = "sqlx")]
mod query;
#[cfg(feature = "sqlx")]
pub mod queue;
#[cfg(feature = "sqlx")]
mod resources;
#[cfg(feature = "sqlx")]
mod schema;

#[cfg(feature = "sqlx")]
pub use fields::{
    Cardinality, CreateField, FieldRow, Fields, FieldsFilter, RelationConfig, UpdateField,
};
#[cfg(feature = "sqlx")]
pub use imports::{
    CreateCsvImport, CreateCsvImportRow, CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate,
    CsvImportRows, CsvImportRowsFilter, CsvImportRun, CsvImportStatus, CsvImports,
};
#[cfg(feature = "sqlx")]
pub use kernel::{Error, Pool, Result, STANDARD_COLUMNS, connect_from_env};
// The `Ledger` port and its record types are wasm-safe and re-exported in both
// builds; the concrete backend differs by feature.
#[cfg(feature = "cloudflare")]
pub use ledger::{
    Actor, AppendRecord, CloudflareLedger, Entity, Ledger, LedgerFilter, LedgerRecord,
};
#[cfg(feature = "sqlx")]
pub use ledger::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord, PostgresLedger};
#[cfg(feature = "sqlx")]
pub use manager::Manager;
#[cfg(feature = "sqlx")]
pub use permissions::{
    CreatePermission, PermissionRow, Permissions, PermissionsFilter, UpdatePermission,
};
#[cfg(feature = "sqlx")]
pub use queue::{BatchRow, Batches, ClaimedJob, CreateBatch, EnqueueJob, JobRow, Jobs};
#[cfg(feature = "sqlx")]
pub use resources::{
    CreateResource, ResourceRow, ResourceWithRelations, Resources, UpdateResource,
};
#[cfg(feature = "sqlx")]
pub use schema::{drop_schema, ensure_schema};
