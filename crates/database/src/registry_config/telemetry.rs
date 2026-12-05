//! Span/metric wrapper for the registry SQL this crate issues directly,
//! since it bypasses `db`'s instrumented `Database` port. [`traced`] is the
//! chokepoint that opens the `db.{operation}` span and emits the
//! `charter.db.*` metrics.

use std::future::Future;
use std::time::Instant;

use otel::{DbOperation, DbQueryMetric};

use crate::registry_config::{Error, Result};

/// A short, stable discriminator for an [`Error`], used as the
/// `exception.type` tag on a failed span (not the full `Display` message,
/// which carries table names, ids, and validation detail).
const fn error_kind(err: &Error) -> &'static str {
    match err {
        Error::Io(_) => "io",
        Error::YamlUnsupported { .. } => "yaml",
        Error::Toml(_) | Error::TomlSerialize(_) => "toml",
        Error::Json(_) => "json",
        Error::UnknownResource(_) => "unknown_resource",
        Error::UnknownField(_) => "unknown_field",
        Error::UnknownFieldType(_) => "unknown_field_type",
        Error::UnknownAction(_) => "unknown_action",
        Error::DanglingForeignKey { .. } => "dangling_foreign_key",
        Error::Db(_) => "db",
        Error::Sqlx(_) => "backend",
        Error::Validation { .. } => "validation",
        Error::WebhookRetryConfig { .. } => "webhook_retry_config",
        Error::UndeclaredReferences(_) => "undeclared_references",
        Error::FieldStillBound { .. } => "field_still_bound",
    }
}

/// Runs one statement inside a `db.{operation}` span against `table`,
/// recording the row count or failure kind, then emits
/// `charter.db.queries` / `charter.db.query.duration`. Records `sql` as
/// `db.query.text` only when [`otel::Telemetry::capture_sql`] allows it.
pub(crate) async fn traced<T, F>(
    telemetry: &otel::Handle,
    operation: DbOperation,
    table: &'static str,
    sql: &str,
    rows: fn(&T) -> u64,
    fut: F,
) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let scope = telemetry.db_span(operation, Some(table));
    if telemetry.capture_sql() {
        scope.db_statement(sql);
    }
    let started = Instant::now();

    let out = scope.run(fut).await;

    match &out {
        Ok(value) => {
            scope.db_rows(rows(value));
        }
        Err(err) => {
            scope.error(error_kind(err), &err.to_string());
        }
    }
    telemetry.record_db_query(&DbQueryMetric {
        operation,
        table: Some(table),
        duration: started.elapsed(),
    });
    out
}

/// `rows` callback for a statement returning a homogeneous row list.
///
/// Takes `&Vec<T>` rather than `&[T]` because it's a `fn` pointer passed to
/// [`traced`]; the deref coercion clippy's `ptr_arg` suggests can't happen there.
#[expect(clippy::ptr_arg)]
pub(crate) fn len_of<T>(rows: &Vec<T>) -> u64 {
    u64::try_from(rows.len()).unwrap_or(u64::MAX)
}

/// `rows` callback for a statement returning at most one row. Takes
/// `&Option<T>` for the same reason as [`len_of`].
#[expect(clippy::ref_option)]
pub(crate) fn one_if_some<T>(row: &Option<T>) -> u64 {
    u64::from(row.is_some())
}

/// `rows` callback for a statement that always returns exactly one row.
pub(crate) const fn exactly_one<T>(_: &T) -> u64 {
    1
}
