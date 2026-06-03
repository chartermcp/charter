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

pub mod auth;
mod client;
mod imports;
mod manager;
mod name;
mod permissions;
mod query;
pub mod queue;
mod record;
mod resources;
mod schema;

pub use client::Client;
pub use fields::{
    Cardinality, CreateField, FieldRow, Fields, FieldsFilter, RelationConfig, UpdateField,
};
pub use imports::{
    CreateCsvImport, CreateCsvImportRow, CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate,
    CsvImportRows, CsvImportRowsFilter, CsvImportRun, CsvImportStatus, CsvImports,
};
pub use kernel::{Error, Pool, Result, STANDARD_COLUMNS, connect_from_env};
pub use ledger::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord};
pub use manager::Manager;
pub use name::safe_table_name;
pub use permissions::{
    CreatePermission, PermissionRow, Permissions, PermissionsFilter, UpdatePermission,
};
pub use query::{DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind};
pub use queue::{BatchRow, Batches, ClaimedJob, CreateBatch, EnqueueJob, JobRow, Jobs};
pub use record::Record;
pub use resources::{
    CreateResource, ResourceRow, ResourceWithRelations, Resources, UpdateResource,
};
pub use schema::{drop_schema, ensure_schema};
