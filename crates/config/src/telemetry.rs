//! Span/metric wrapper for the registry SQL this crate issues directly.
//!
//! Unlike the record data plane, config's import/export path talks to sqlx
//! directly rather than through `db`'s instrumented `Database` port, so
//! without this every registry read/upsert would be a hole in the trace.
//! [`traced`] is the single chokepoint: it opens the `db.{operation}` span,
//! tags the outcome, and emits the `charter.db.*` pair.

use std::future::Future;
use std::time::Instant;

use otel::{DbOperation, DbQueryMetric};

use crate::{Error, Result};

/// A short, stable discriminator for an [`Error`], used as the
/// `exception.type` tag on a failed span (not the full `Display` message,
/// which carries table names, ids, and validation detail).
const fn error_kind(err: &Error) -> &'static str {
    match err {
        Error::Io(_) => "io",
        Error::Yaml(_) => "yaml",
        Error::Toml(_) | Error::TomlSerialize(_) => "toml",
        Error::Json(_) => "json",
        Error::UnknownResource(_) => "unknown_resource",
        Error::UnknownFieldType(_) => "unknown_field_type",
        Error::UnknownAction(_) => "unknown_action",
        Error::DanglingForeignKey { .. } => "dangling_foreign_key",
        Error::Db(_) => "db",
        Error::Sqlx(_) => "backend",
        Error::Validation { .. } => "validation",
    }
}

/// Run one statement inside a `db.{operation}` span against `table`, tagging
/// the row count (via `rows`) on success or the failure kind on error, then
/// emit `charter.db.queries` / `charter.db.query.duration`.
///
/// `sql` is recorded as `db.query.text` only when
/// [`otel::Telemetry::capture_sql`] permits it, honored uniformly across the
/// workspace even though registry SQL embeds no user literals.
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
#[allow(clippy::ptr_arg)]
pub(crate) fn len_of<T>(rows: &Vec<T>) -> u64 {
    u64::try_from(rows.len()).unwrap_or(u64::MAX)
}

/// `rows` callback for a statement returning at most one row. Takes
/// `&Option<T>` for the same reason as [`len_of`].
#[allow(clippy::ref_option)]
pub(crate) fn one_if_some<T>(row: &Option<T>) -> u64 {
    u64::from(row.is_some())
}

/// `rows` callback for a statement that always returns exactly one row.
pub(crate) const fn exactly_one<T>(_: &T) -> u64 {
    1
}
