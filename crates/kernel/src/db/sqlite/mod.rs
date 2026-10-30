//! SQLite-backed [`Database`] (sqlx), with a Postgres-SQL preprocessor so
//! existing repository strings keep working.

mod rewrite;

use std::time::Instant;

use async_trait::async_trait;
use otel::{DbOperation, DbQueryMetric};
use rewrite::{RewriteMode, rewrite_pg_sql_for_sqlite};
use serde_json::{Map, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, Column, Executor, Row, SqlitePool, TypeInfo, ValueRef};
use uuid::Uuid;

use crate::db::{
    Database, DatabaseError, DatabaseResult as Result, DbFilter, DbListQuery, DbRead, ReadPage,
    Record, Transaction, safe_table_name,
};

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

/// Bind `params` and map each row to JSON according to `mode`.
async fn run_execute<'e, E>(
    executor: E,
    sql: &str,
    params: &[Value],
    telemetry: &otel::Handle,
) -> Result<Vec<Value>>
where
    E: Executor<'e, Database = sqlx::Sqlite>,
{
    let rewritten = rewrite_pg_sql_for_sqlite(sql);
    let operation = DbOperation::from_sql(&rewritten.sql);
    let scope = telemetry.db_span(operation, None);
    if telemetry.capture_sql() {
        scope.db_statement(&rewritten.sql);
    }
    let started = Instant::now();

    let out = scope
        .run(async {
            let mut q = sqlx::query(AssertSqlSafe(rewritten.sql.clone())).persistent(false);
            for param in params {
                q = bind_value(q, param)?;
            }
            let rows = q.fetch_all(executor).await?;
            rows.iter()
                .map(|row| row_to_json(row, rewritten.mode))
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

fn bind_value<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    param: &'q Value,
) -> Result<sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>> {
    Ok(match param {
        Value::Null => q.bind(Option::<String>::None),
        Value::Bool(b) => q.bind(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => q.bind(i),
            None => q.bind(n.as_f64().unwrap_or_default()),
        },
        Value::String(s) => q.bind(s.as_str()),
        other @ (Value::Array(_) | Value::Object(_)) => {
            let text = serde_json::to_string(other)
                .map_err(|err| DatabaseError::Internal(format!("encoding JSON param: {err}")))?;
            q.bind(text)
        }
    })
}

fn row_to_json(row: &SqliteRow, mode: RewriteMode) -> Result<Value> {
    match mode {
        RewriteMode::RowObject => sqlite_row_to_object(row),
        RewriteMode::ScalarJson => value_from_sql_cell(row, 0, None),
        RewriteMode::ScalarBool => scalar_bool(row),
        RewriteMode::PassthroughJson => {
            let text: String = row.try_get(0)?;
            serde_json::from_str(&text)
                .map_err(|err| DatabaseError::Internal(format!("parsing JSON cell: {err}")))
        }
    }
}

/// SQLite `EXISTS` is an integer. Callers deserialize the JSON bool Postgres
/// would have produced from `to_jsonb`.
fn scalar_bool(row: &SqliteRow) -> Result<Value> {
    let value = value_from_sql_cell(row, 0, None)?;
    Ok(match value {
        Value::Bool(flag) => Value::Bool(flag),
        Value::Number(number) => Value::Bool(number.as_i64().is_some_and(|n| n != 0)),
        Value::Null => Value::Null,
        other @ (Value::String(_) | Value::Array(_) | Value::Object(_)) => other,
    })
}

/// Build a JSON object from every column in `row`. TEXT that parses as a JSON
/// object/array stays nested (jsonb columns stored as TEXT). INTEGER columns
/// that Charter stores as booleans are emitted as JSON bools so repository
/// `query_as` deserializers keep working.
fn sqlite_row_to_object(row: &SqliteRow) -> Result<Value> {
    let mut map = Map::new();
    for col in row.columns() {
        let name = col.name().to_owned();
        let value = value_from_sql_cell(row, col.ordinal(), Some(name.as_str()))?;
        map.insert(name, value);
    }
    Ok(Value::Object(map))
}

fn value_from_sql_cell(row: &SqliteRow, index: usize, column: Option<&str>) -> Result<Value> {
    let raw = row.try_get_raw(index)?;
    if raw.is_null() {
        return Ok(Value::Null);
    }
    let type_info = raw.type_info();
    let type_name = type_info.name();
    match type_name {
        "INTEGER" | "INT" | "BIGINT" | "SMALLINT" | "TINYINT" => {
            let n: i64 = row.try_get(index)?;
            if column.is_some_and(is_sqlite_bool_column) && (n == 0 || n == 1) {
                return Ok(Value::Bool(n != 0));
            }
            Ok(Value::Number(n.into()))
        }
        "REAL" | "FLOAT" | "DOUBLE" => {
            let n: f64 = row.try_get(index)?;
            Ok(serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number))
        }
        "BLOB" => {
            let bytes: Vec<u8> = row.try_get(index)?;
            // sqlx historically encoded Uuid as 16-byte BLOB; prefer dashed TEXT.
            if bytes.len() == 16
                && let Ok(id) = Uuid::from_slice(&bytes)
            {
                return Ok(Value::String(id.to_string()));
            }
            Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        }
        // TEXT and anything else: try JSON parse for objects/arrays, else string.
        _ => {
            let text: String = row.try_get(index)?;
            if (text.starts_with('{') && text.ends_with('}'))
                || (text.starts_with('[') && text.ends_with(']'))
            {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    return Ok(v);
                }
            }
            Ok(Value::String(text))
        }
    }
}

/// Metadata / auth columns stored as INTEGER 0/1 on SQLite but deserialized as
/// `bool` in repository row types.
fn is_sqlite_bool_column(name: &str) -> bool {
    matches!(
        name,
        "enabled"
            | "read_only"
            | "allow_anonymous_access"
            | "email_verified"
            | "banned"
            | "required"
            | "sortable"
            | "searchable"
            | "is_unique"
    )
}

/// SQLite-backed [`Database`].
#[derive(Debug, Clone)]
pub struct Sqlite {
    pool: SqlitePool,
    telemetry: otel::Handle,
}

impl Sqlite {
    /// Wraps `pool` with a no-op [`otel::Handle`]. Use [`Sqlite::with_telemetry`] for a real one.
    pub fn new(pool: SqlitePool) -> Self {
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

    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

#[async_trait]
impl Database for Sqlite {
    fn dialect(&self) -> crate::Dialect {
        crate::Dialect::Sqlite
    }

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
                let id = Uuid::new_v4();
                let now = chrono::Utc::now();
                let data_text = serde_json::to_string(data)
                    .map_err(|err| DatabaseError::Internal(format!("encoding row data: {err}")))?;
                // Bind id/timestamps explicitly: the table DEFAULT is a bare
                // 32-char hex blob that sqlx cannot decode as Uuid.
                let sql = format!(
                    r#"INSERT INTO "{t}" (id, created_at, updated_at, data)
                       VALUES ($1, $2, $3, $4)
                       RETURNING id, created_at, updated_at, deleted_at, data"#
                );
                let row = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
                    .bind(id)
                    .bind(now)
                    .bind(now)
                    .bind(data_text)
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
                let rows = crate::db::query::sqlite::run_list(
                    &self.pool,
                    table,
                    &opts,
                    std::slice::from_ref(&id),
                )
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
            .run(crate::db::query::sqlite::run_list(
                &self.pool,
                table,
                query,
                &[],
            ))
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
                    limit: i64::try_from(ids.len()).unwrap_or(i64::MAX),
                    offset: 0,
                };
                crate::db::query::sqlite::run_list(&self.pool, table, &opts, ids).await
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
                    return crate::db::query::sqlite::run_count(&self.pool, table, opts).await;
                }
                let t = safe_table_name(table);
                let sql = format!(r#"SELECT COUNT(*) FROM "{t}" WHERE deleted_at IS NULL"#);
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
            .run(crate::db::query::sqlite::run_read(&self.pool, table, query))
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
            .run(crate::db::query::sqlite::run_update(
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
            .run(crate::db::query::sqlite::run_delete(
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

    async fn scope_admits(&self, candidate: &Value, row_scope: &[DbFilter]) -> Result<bool> {
        let scope = self.telemetry.db_span(DbOperation::Select, None);
        let started = Instant::now();

        let out = scope
            .run(crate::db::query::sqlite::run_scope_admits(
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

    async fn execute(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
        run_execute(&self.pool, sql, params, &self.telemetry).await
    }

    async fn begin(&self) -> Result<Box<dyn Transaction>> {
        let tx = self.pool.begin().await?;
        Ok(Box::new(SqliteTransaction {
            tx: Some(tx),
            telemetry: std::sync::Arc::clone(&self.telemetry),
        }))
    }
}

struct SqliteTransaction {
    tx: Option<sqlx::Transaction<'static, sqlx::Sqlite>>,
    telemetry: otel::Handle,
}

#[async_trait]
impl Transaction for SqliteTransaction {
    fn dialect(&self) -> crate::Dialect {
        crate::Dialect::Sqlite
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DatabaseExt;

    #[tokio::test]
    async fn exists_to_jsonb_decodes_as_bool_and_count_stays_a_number() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE metadata_resources (name TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        let db = Sqlite::new(pool);
        let sql = "SELECT to_jsonb(EXISTS (SELECT 1 FROM metadata_resources WHERE name = $1))";
        let missing = db
            .query_as::<bool>(sql, &[serde_json::json!("lists")])
            .await
            .unwrap();
        assert_eq!(missing, vec![false]);

        sqlx::query("INSERT INTO metadata_resources (name) VALUES ('lists')")
            .execute(db.pool())
            .await
            .unwrap();
        let present = db
            .query_as::<bool>(sql, &[serde_json::json!("lists")])
            .await
            .unwrap();
        assert_eq!(present, vec![true]);

        let count = db
            .query_as::<i64>("SELECT to_jsonb(count(*)) FROM metadata_resources", &[])
            .await
            .unwrap();
        assert_eq!(count, vec![1]);
    }
}
