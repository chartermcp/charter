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

//! Data-access layer: the [`Database`] port and its native sqlx Postgres backend.
//!
//! [`Postgres`] is a native sqlx/`PgPool` backend, paired with the schema
//! [`Manager`], the bounded-context repositories, and `connect`. Connection
//! settings are passed in as [`ConnectOptions`]; nothing here reads the
//! environment.
//!
//! **Known telemetry gap**: only [`Postgres`] (the [`Database`] port impl) is
//! instrumented with `db.*` spans and `charter.db.*` metrics. `db::auth::*`
//! and `db::queue::{Jobs, Batches}` hold their own `PgPool` and call `sqlx`
//! directly, bypassing the port entirely, so those queries emit no telemetry.
//! Routing them through `Database` is a deliberate follow-up, not part of
//! this change.

mod database;
mod error;
mod list_query;
mod name;
mod record;

pub use database::{Database, DatabaseExt, Transaction, TransactionExt};
pub use error::{DatabaseError, DatabaseResult};
pub use list_query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
};
pub use name::safe_table_name;
pub use record::Record;

// Native Postgres backend.
mod postgres;
pub use postgres::Postgres;

// Schema management, the sqlx query builder, and the bounded-context
// repositories/re-exports.
pub mod auth;
mod fields;
mod imports;
mod manager;
mod permissions;
mod query;
pub mod queue;
mod resources;
mod schema;
mod webhooks;

pub use fields::{
    Cardinality, CreateField, FieldRow, Fields, FieldsFilter, RelationConfig, UpdateField,
};
pub use imports::{
    CreateCsvImport, CreateCsvImportRow, CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate,
    CsvImportRows, CsvImportRowsFilter, CsvImportRun, CsvImportStatus, CsvImports,
};
pub use kernel::{
    ConnectOptions, DEFAULT_MAX_CONNECTIONS, Error, Pool, Result, STANDARD_COLUMNS, connect,
};
pub use ledger::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord, PostgresLedger};
pub use manager::Manager;
pub use permissions::{
    CreatePermission, PermissionRow, Permissions, PermissionsFilter, UpdatePermission,
};
pub use queue::{BatchRow, Batches, ClaimedJob, CreateBatch, EnqueueJob, JobRow, Jobs};
pub use resources::{
    CreateResource, ResourceRow, ResourceWithRelations, Resources, UpdateResource,
};
pub use schema::{drop_schema, ensure_schema};
pub use webhooks::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};
