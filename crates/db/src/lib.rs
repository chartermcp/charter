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

//! Data-access layer: the [`Database`] port and its sqlx Postgres / SQLite
//! backends. Connection settings are passed in as [`ConnectOptions`]; nothing
//! here reads the environment.
//!
//! **Known telemetry gap**: `db::queue::{Jobs, Batches}` holds its own
//! `PgPool` and calls `sqlx` directly, bypassing the [`Database`] port, so
//! those queries emit no `db.*`/`charter.db.*` telemetry — routing them
//! through the port needs transaction support for `FOR UPDATE SKIP LOCKED`
//! claiming, which hasn't been done yet.

mod database;
mod error;
mod list_query;
mod name;
mod record;

pub use database::{Database, DatabaseExt, Transaction, TransactionExt};
pub use error::{DatabaseError, DatabaseResult};
pub use list_query::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
    MAX_LIKE_PATTERN_LEN, MAX_LIKE_WILDCARDS, escape_like_pattern, is_timestamp_literal,
    validate_like_pattern,
};
pub use name::safe_table_name;
pub use record::Record;

mod postgres;
pub use postgres::Postgres;

mod sqlite;
pub use sqlite::Sqlite;

pub mod auth;
mod fields;
mod imports;
mod manager;
mod permissions;
mod query;
pub mod queue;
mod resource_fields;
mod resources;
mod schema;
mod webhooks;

pub use fields::{Cardinality, CreateField, FieldRow, Fields, RelationConfig, UpdateField};
pub use imports::{
    CreateCsvImport, CreateCsvImportRow, CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate,
    CsvImportRows, CsvImportRowsFilter, CsvImportRun, CsvImportStatus, CsvImports,
};
pub use kernel::{
    ConnectOptions, DEFAULT_DEV_SQLITE_URL, DEFAULT_MAX_CONNECTIONS, Dialect, Error, Pool,
    RESERVED_TABLE_PREFIX, Result, STANDARD_COLUMNS, STANDARD_COLUMNS_SQLITE, connect,
};
pub use ledger::{
    Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord, PostgresLedger, SqliteLedger,
    ledger_for_pool,
};
pub use manager::{Manager, SchemaManager, SqliteManager, needs_data_key_index, schema_manager};
pub use permissions::{
    CreatePermission, PermissionRow, Permissions, PermissionsFilter, UpdatePermission,
};
pub use queue::{
    BatchRow, Batches, BatchesStore, ClaimedJob, CreateBatch, EnqueueJob, JobRow, JobStore, Jobs,
    SqliteBatches, SqliteJobs,
};
pub use resource_fields::{
    AttachField, ResourceField, ResourceFieldRow, ResourceFields, ResourceFieldsFilter,
    UpdateResourceField,
};
pub use resources::{
    CreateResource, ResourceRow, ResourceWithRelations, Resources, UpdateResource,
};
pub use schema::{
    MIGRATOR, MigrationStatus, SQLITE_MIGRATOR, drop_schema, migrate, migration_status,
    reset_schema,
};
pub use webhooks::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};

use std::sync::Arc;

/// Build a dialect-appropriate [`Database`] for `pool`.
#[must_use]
pub fn database_for_pool(pool: &Pool, telemetry: otel::Handle) -> Arc<dyn Database> {
    match pool {
        Pool::Postgres(pg) => Arc::new(Postgres::new(pg.clone()).with_telemetry(telemetry)),
        Pool::Sqlite(sqlite) => Arc::new(Sqlite::new(sqlite.clone()).with_telemetry(telemetry)),
    }
}
