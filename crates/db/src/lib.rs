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

use std::env;

use sqlx::PgPool;
use sqlx::error::ErrorKind;
use sqlx::postgres::{PgDatabaseError, PgPoolOptions};

pub mod auth;
mod client;
mod fields;
mod imports;
mod manager;
mod name;
mod permissions;
mod query;
pub mod queue;
mod record;
mod resources;
mod schema;
mod webhooks;

pub use client::Client;
pub use fields::{
    Cardinality, CreateField, FieldRow, Fields, FieldsFilter, RelationConfig, UpdateField,
};
pub use imports::{
    CreateCsvImport, CreateCsvImportRow, CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate,
    CsvImportRows, CsvImportRowsFilter, CsvImportRun, CsvImportStatus, CsvImports,
};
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
pub use sqlx::PgPool as Pool;
pub use webhooks::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("environment variable {0} is not set")]
    EnvMissing(&'static str),
    #[error("invalid jsonb key or path: {0}")]
    InvalidJsonKey(String),
    #[error("unique violation{}", .constraint.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    UniqueViolation {
        constraint: Option<String>,
        detail: Option<String>,
    },
    #[error("foreign key violation{}", .constraint.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    ForeignKeyViolation {
        constraint: Option<String>,
        detail: Option<String>,
    },
    #[error("not-null violation{}", .column.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    NotNullViolation { column: Option<String> },
    #[error("check violation{}", .constraint.as_deref().map(|c| format!(" on `{c}`")).unwrap_or_default())]
    CheckViolation { constraint: Option<String> },
    #[error(transparent)]
    Sqlx(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        classify_error(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Classify a raw `sqlx::Error` into one of the structured constraint-violation
/// variants when possible, otherwise wrap it as `Sqlx`. This is the only place
/// the crate inspects `PgDatabaseError` directly.
fn classify_error(err: sqlx::Error) -> Error {
    let Some(db_err) = err.as_database_error() else {
        return Error::Sqlx(err);
    };
    let pg = db_err.try_downcast_ref::<PgDatabaseError>();
    let constraint = pg.and_then(|p| p.constraint()).map(str::to_owned);
    let detail = pg.and_then(|p| p.detail()).map(str::to_owned);
    let column = pg.and_then(|p| p.column()).map(str::to_owned);

    match db_err.kind() {
        ErrorKind::UniqueViolation => Error::UniqueViolation { constraint, detail },
        ErrorKind::ForeignKeyViolation => Error::ForeignKeyViolation { constraint, detail },
        ErrorKind::NotNullViolation => Error::NotNullViolation { column },
        ErrorKind::CheckViolation => Error::CheckViolation { constraint },
        ErrorKind::ExclusionViolation | ErrorKind::Other | _ => Error::Sqlx(err),
    }
}

/// Canonical column shape (name, `information_schema.columns.data_type`).
pub const STANDARD_COLUMNS: &[(&str, &str)] = &[
    ("id", "uuid"),
    ("created_at", "timestamp with time zone"),
    ("updated_at", "timestamp with time zone"),
    ("deleted_at", "timestamp with time zone"),
    ("data", "jsonb"),
];

/// Open a pool from `DATABASE_URL`. `DATABASE_MAX_CONNECTIONS` is honored if
/// set (defaults to 10). The returned pool is cheap to clone and is shared by
/// `Manager` and `Client`.
pub async fn connect_from_env() -> Result<PgPool> {
    let url = env::var("DATABASE_URL").map_err(|_| Error::EnvMissing("DATABASE_URL"))?;
    let max_conns: u32 = env::var("DATABASE_MAX_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    PgPoolOptions::new()
        .max_connections(max_conns)
        .connect(&url)
        .await
        .map_err(Into::into)
}
