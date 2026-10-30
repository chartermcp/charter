use std::time::Instant;

use async_trait::async_trait;
use otel::{DbOperation, DbQueryMetric};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Executor, PgPool, Row};
use uuid::Uuid;

use crate::db::{DbFilter, DbListQuery, DbRead, ReadPage};

use crate::db::{
    ConnectOptions, Database, DatabaseError, DatabaseResult as Result, Record, Transaction,
    connect, safe_table_name,
};

/// A short, stable discriminator for a [`DatabaseError`], used as the
/// `exception.type` span tag. Not the full `Display` message, which can carry
/// high-cardinality text (constraint names, details) unsuitable for grouping.
const fn error_kind(err: &DatabaseError) -> &'static str {
    match err {
        DatabaseError::InvalidJsonKey(_) => "invalid_json_key",
        DatabaseError::ReservedTableName(_) => "reserved_table_name",
        DatabaseError::UniqueViolation { .. } => "unique_violation",
        DatabaseError::ForeignKeyViolation { .. } => "foreign_key_violation",
        DatabaseError::NotNullViolation { .. } => "not_null_violation",
        DatabaseError::CheckViolation { .. } => "check_violation",
        DatabaseError::Backend(_) => "backend",
        DatabaseError::Internal(_) => "internal",
    }
}

/// Bind `params` positionally and read column 0 of each row as jsonb. Shared by
/// [`Postgres::execute`] and [`PgTransaction::execute`] so binding/decoding rules
/// stay identical. `table` is always `None` on the span/metric here: the table
/// name is embedded in the caller's `sql` text, not passed structurally, so it
/// can't be attached as a tag without parsing the statement.
async fn run_execute<'e, E>(
    executor: E,
    sql: &str,
    params: &[Value],
    telemetry: &otel::Handle,
) -> Result<Vec<Value>>
where
    E: Executor<'e, Database = sqlx::Postgres>,
{
    let operation = DbOperation::from_sql(sql);
    let scope = telemetry.db_span(operation, None);
    if telemetry.capture_sql() {
        scope.db_statement(sql);
    }
    let started = Instant::now();

    let out = scope
        .run(async {
            // Not persistent: every call re-derives each `$n`'s Postgres type from
            // this call's own `Value` variant (e.g. `Value::Null` binds as text,
            // an object/array binds as jsonb). sqlx's prepared-statement cache
            // keys purely on SQL text per connection, so caching here would let
            // one call's inferred types leak into a later call with the same SQL
            // text but a different param shape — corrupting jsonb params bound
            // after an earlier NULL for the same slot poisoned the connection's
            // cached statement.
            let mut q = sqlx::query(AssertSqlSafe(sql.to_owned())).persistent(false);
            for param in params {
                q = match param {
                    Value::Null => q.bind(Option::<String>::None),
                    Value::Bool(b) => q.bind(*b),
                    Value::Number(n) => match n.as_i64() {
                        Some(i) => q.bind(i),
                        None => q.bind(n.as_f64().unwrap_or_default()),
                    },
                    Value::String(s) => q.bind(s.clone()),
                    // sqlx encodes serde_json::Value as jsonb.
                    other @ (Value::Array(_) | Value::Object(_)) => q.bind(other.clone()),
                };
            }
            let rows = q.fetch_all(executor).await?;
            rows.iter()
                .map(|row| row.try_get::<Value, _>(0).map_err(Into::into))
                .collect::<Result<Vec<Value>>>()
        })
        .await;

    match &out {
        Ok(rows) => {
            scope.db_rows(u64::try_from(rows.len()).unwrap_or(u64::MAX));
        }
        Err(err) => {
            scope.error(error_kind(err), &err.to_string());
        }
    }
    telemetry.record_db_query(&DbQueryMetric {
        operation,
        table: None,
        duration: started.elapsed(),
    });

    out
}

/// Postgres-backed [`Database`] (native, sqlx).
///
/// Wraps a `PgPool`; read/update/delete operations filter out soft-deleted rows
/// unless using `restore` or `hard_delete`. Never mutates the schema — use
/// `Manager` for that.
#[derive(Debug, Clone)]
pub struct Postgres {
    pool: PgPool,
    telemetry: otel::Handle,
}

impl Postgres {
    /// Wraps `pool` with a no-op [`otel::Handle`]. Use [`Postgres::with_telemetry`] for a real one.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            telemetry: otel::noop(),
        }
    }

    /// Attach a telemetry handle, replacing the default no-op one.
    #[must_use]
    pub fn with_telemetry(self, telemetry: otel::Handle) -> Self {
        Self { telemetry, ..self }
    }

    /// Creates a `Postgres` instance from a connection URL, using the default
    /// pool size. Use [`Postgres::connect`] to set it.
    pub async fn from_url(url: &str) -> Result<Self> {
        Self::connect(&ConnectOptions::new(url)).await
    }

    /// Creates a `Postgres` instance from explicit [`ConnectOptions`].
    pub async fn connect(options: &ConnectOptions) -> Result<Self> {
        let pool = connect(options).await?;
        let pool = pool.as_postgres().cloned().ok_or_else(|| {
            DatabaseError::Internal("expected a postgres DATABASE_URL".to_owned())
        })?;
        Ok(Self::new(pool))
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Match rows whose `data` contains `filter` (jsonb `@>`). Postgres-specific,
    /// so it stays off the `Store` port.
    pub async fn find(&self, table: &str, filter: &Value, limit: i64) -> Result<Vec<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"SELECT id, created_at, updated_at, deleted_at, data
               FROM "{t}" WHERE data @> $1 AND deleted_at IS NULL
               ORDER BY created_at DESC LIMIT $2"#
        );
        let rows = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
            .bind(filter)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    /// Undo a soft delete.
    pub async fn restore(&self, table: &str, id: Uuid) -> Result<bool> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"UPDATE "{t}" SET deleted_at = NULL, updated_at = now()
               WHERE id = $1 AND deleted_at IS NOT NULL"#
        );
        let result = sqlx::query(AssertSqlSafe(sql))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Permanently remove the row regardless of soft-delete state.
    pub async fn hard_delete(&self, table: &str, id: Uuid) -> Result<bool> {
        let t = safe_table_name(table);
        let sql = format!(r#"DELETE FROM "{t}" WHERE id = $1"#);
        let result = sqlx::query(AssertSqlSafe(sql))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[async_trait]
impl Database for Postgres {
    fn dialect(&self) -> crate::Dialect {
        crate::Dialect::Postgres
    }

    /// Touches no tables, so it works before any schema exists.
    async fn ping(&self) -> Result<()> {
        let scope = self.telemetry.db_span(DbOperation::Ping, None);
        let started = Instant::now();

        let out = scope
            .run(async {
                sqlx::query("SELECT 1").execute(&self.pool).await?;
                Ok(())
            })
            .await;

        if let Err(err) = &out {
            scope.error(error_kind(err), &err.to_string());
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Ping,
            table: None,
            duration: started.elapsed(),
        });
        out
    }

    async fn insert(&self, table: &str, data: &Value) -> Result<Record> {
        let scope = self.telemetry.db_span(DbOperation::Insert, Some(table));
        let started = Instant::now();

        let out = scope
            .run(async {
                let t = safe_table_name(table);
                let sql = format!(
                    r#"INSERT INTO "{t}" (data) VALUES ($1)
                       RETURNING id, created_at, updated_at, deleted_at, data"#
                );
                let row = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
                    .bind(data)
                    .fetch_one(&self.pool)
                    .await?;
                Ok(row)
            })
            .await;

        match &out {
            Ok(_) => {
                scope.db_rows(1);
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Insert,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    async fn get(&self, table: &str, id: Uuid, row_scope: &[DbFilter]) -> Result<Option<Record>> {
        let scope = self.telemetry.db_span(DbOperation::Select, Some(table));
        let started = Instant::now();

        let out = scope
            .run(async {
                let opts = DbListQuery {
                    filters: row_scope.to_vec(),
                    sort: None,
                    limit: 1,
                    offset: 0,
                };
                let rows =
                    crate::db::query::run_list(&self.pool, table, &opts, std::slice::from_ref(&id))
                        .await?;
                Ok(rows.into_iter().next())
            })
            .await;

        match &out {
            Ok(row) => {
                scope.db_rows(u64::from(row.is_some()));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    async fn list(&self, table: &str, query: &DbListQuery) -> Result<Vec<Record>> {
        let scope = self.telemetry.db_span(DbOperation::Select, Some(table));
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::run_list(&self.pool, table, query, &[]))
            .await;

        match &out {
            Ok(records) => {
                scope.db_rows(u64::try_from(records.len()).unwrap_or(u64::MAX));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    async fn list_by_ids(
        &self,
        table: &str,
        ids: &[Uuid],
        row_scope: &[DbFilter],
    ) -> Result<Vec<Record>> {
        let scope = self.telemetry.db_span(DbOperation::Select, Some(table));
        let started = Instant::now();

        let out = scope
            .run(async {
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                let opts = DbListQuery {
                    filters: row_scope.to_vec(),
                    sort: None,
                    // `ids` already bounds the result; this only keeps the
                    // shared builder's mandatory LIMIT from truncating it.
                    limit: i64::try_from(ids.len()).unwrap_or(i64::MAX),
                    offset: 0,
                };
                crate::db::query::run_list(&self.pool, table, &opts, ids).await
            })
            .await;

        match &out {
            Ok(records) => {
                scope.db_rows(u64::try_from(records.len()).unwrap_or(u64::MAX));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> Result<i64> {
        let scope = self.telemetry.db_span(DbOperation::Count, Some(table));
        let started = Instant::now();

        let out = scope
            .run(async {
                if let Some(opts) = filter {
                    return crate::db::query::run_count(&self.pool, table, opts).await;
                }
                let t = safe_table_name(table);
                let sql = format!(r#"SELECT COUNT(*)::bigint FROM "{t}" WHERE deleted_at IS NULL"#);
                let (c,): (i64,) = sqlx::query_as(AssertSqlSafe(sql))
                    .fetch_one(&self.pool)
                    .await?;
                Ok(c)
            })
            .await;

        match &out {
            Ok(count) => {
                scope.db_rows(u64::try_from(*count).unwrap_or(0));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Count,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    async fn read(&self, table: &str, query: &DbRead) -> Result<ReadPage> {
        let scope = self.telemetry.db_span(DbOperation::Select, Some(table));
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::postgres::run_read(
                &self.pool, table, query,
            ))
            .await;

        match &out {
            Ok(page) => {
                scope.db_rows(u64::try_from(page.rows.len()).unwrap_or(u64::MAX));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    /// Replace `data` wholesale. Partial-merge (PATCH) semantics are reconstructed
    /// by the caller, so backends needn't implement a jsonb merge operator.
    async fn update(
        &self,
        table: &str,
        id: Uuid,
        data: &Value,
        row_scope: &[DbFilter],
    ) -> Result<Option<Record>> {
        let scope = self.telemetry.db_span(DbOperation::Update, Some(table));
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::run_update(
                &self.pool, table, id, data, row_scope,
            ))
            .await;

        match &out {
            Ok(row) => {
                scope.db_rows(u64::from(row.is_some()));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Update,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    async fn delete(&self, table: &str, id: Uuid, row_scope: &[DbFilter]) -> Result<bool> {
        let scope = self.telemetry.db_span(DbOperation::Delete, Some(table));
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::run_delete(
                &self.pool, table, id, row_scope,
            ))
            .await;

        match &out {
            Ok(deleted) => {
                scope.db_rows(u64::from(*deleted));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Delete,
            table: Some(table),
            duration: started.elapsed(),
        });
        out
    }

    /// Runs against a one-row subquery rather than the table, so nothing is
    /// written and the row need not exist yet.
    async fn scope_admits(&self, candidate: &Value, row_scope: &[DbFilter]) -> Result<bool> {
        let scope = self.telemetry.db_span(DbOperation::Select, None);
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::run_scope_admits(
                &self.pool, candidate, row_scope,
            ))
            .await;

        if let Err(err) = &out {
            scope.error(error_kind(err), &err.to_string());
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: None,
            duration: started.elapsed(),
        });
        out
    }

    /// Explodes the candidates server-side and returns the lowest offending
    /// ordinal, so a fifty-thousand-row import costs one statement.
    async fn scope_rejects_any(
        &self,
        candidates: &[Value],
        row_scope: &[DbFilter],
    ) -> Result<Option<usize>> {
        let scope = self.telemetry.db_span(DbOperation::Select, None);
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::run_scope_rejects_any(
                &self.pool, candidates, row_scope,
            ))
            .await;

        if let Err(err) = &out {
            scope.error(error_kind(err), &err.to_string());
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation: DbOperation::Select,
            table: None,
            duration: started.elapsed(),
        });
        out
    }

    /// See [`run_execute`] for the binding rules.
    async fn execute(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
        run_execute(&self.pool, sql, params, &self.telemetry).await
    }

    async fn begin(&self) -> Result<Box<dyn Transaction>> {
        let tx = self.pool.begin().await?;
        Ok(Box::new(PgTransaction {
            tx: Some(tx),
            telemetry: std::sync::Arc::clone(&self.telemetry),
        }))
    }
}

/// Concrete [`Transaction`] handle wrapping an owned sqlx transaction, held in
/// an `Option` so `commit` (which consumes `self` in sqlx) can move it out
/// while keeping the object-safe `&mut self` receiver.
struct PgTransaction {
    tx: Option<sqlx::Transaction<'static, sqlx::Postgres>>,
    telemetry: otel::Handle,
}

#[async_trait]
impl Transaction for PgTransaction {
    fn dialect(&self) -> crate::Dialect {
        crate::Dialect::Postgres
    }

    async fn execute(&mut self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
        let conn = self
            .tx
            .as_deref_mut()
            .ok_or_else(|| DatabaseError::Internal("transaction already finished".to_owned()))?;
        run_execute(conn, sql, params, &self.telemetry).await
    }

    async fn commit(&mut self) -> Result<()> {
        self.tx
            .take()
            .ok_or_else(|| DatabaseError::Internal("transaction already finished".to_owned()))?
            .commit()
            .await?;
        Ok(())
    }
}
