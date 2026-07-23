use async_trait::async_trait;
use serde_json::Value;
use sqlx::{AssertSqlSafe, Executor, PgPool, Row};
use uuid::Uuid;

use crate::DbListQuery;

use crate::{
    Database, DatabaseError, DatabaseResult as Result, Record, Transaction, connect,
    connect_from_env, safe_table_name,
};

/// Bind `params` positionally and read column 0 of each row as jsonb. Shared by
/// [`Postgres::execute`] (over the pool) and [`PgTransaction::execute`] (over a
/// transaction's connection) so the binding/decoding rules stay identical. The
/// runtime string goes through `AssertSqlSafe` (sqlx's vetted-query gate) and
/// values are bound, never interpolated.
async fn run_execute<'e, E>(executor: E, sql: &str, params: &[Value]) -> Result<Vec<Value>>
where
    E: Executor<'e, Database = sqlx::Postgres>,
{
    let mut q = sqlx::query(AssertSqlSafe(sql.to_owned()));
    for param in params {
        q = match param {
            Value::Null => q.bind(Option::<String>::None),
            Value::Bool(b) => q.bind(*b),
            Value::Number(n) => match n.as_i64() {
                Some(i) => q.bind(i),
                None => q.bind(n.as_f64().unwrap_or_default()),
            },
            Value::String(s) => q.bind(s.clone()),
            // Arrays and objects bind as jsonb.
            other @ (Value::Array(_) | Value::Object(_)) => q.bind(other.clone()),
        };
    }
    let rows = q.fetch_all(executor).await?;
    rows.iter()
        .map(|row| row.try_get::<Value, _>(0).map_err(Into::into))
        .collect()
}

/// Postgres-backed [`Database`] (native, sqlx).
///
/// Wraps a `PgPool`; the portable DML lives in the `Database` impl below, and a
/// few Postgres-only extras (jsonb containment search, restore, hard delete) stay
/// as inherent methods off the port.
///
/// All read/update/delete operations transparently filter out soft-deleted rows
/// (`deleted_at IS NULL`). Use `restore` or `hard_delete` to operate on
/// soft-deleted rows directly. `Postgres` never mutates the schema — use `Manager`
/// for that.
#[derive(Debug, Clone)]
pub struct Postgres {
    pool: PgPool,
}

impl Postgres {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Creates a `Postgres` instance from an explicit connection URL.
    ///
    /// `DATABASE_MAX_CONNECTIONS` is still honored.
    pub async fn from_url(url: &str) -> Result<Self> {
        let pool = connect(url)
            .await
            .map_err(|e| DatabaseError::Backend(e.to_string()))?;
        Ok(Self::new(pool))
    }

    /// Creates a `Postgres` instance from environment variables.
    ///
    /// Requires `DATABASE_URL` to be set; `DATABASE_MAX_CONNECTIONS` is optional.
    pub async fn from_env() -> Result<Self> {
        let pool = connect_from_env()
            .await
            .map_err(|e| DatabaseError::Backend(e.to_string()))?;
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
    /// Round-trip a trivial `SELECT 1` to confirm the pool can reach Postgres.
    /// Touches no tables so it works before any schema exists.
    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn insert(&self, table: &str, data: &Value) -> Result<Record> {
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
    }

    async fn get(&self, table: &str, id: Uuid) -> Result<Option<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"SELECT id, created_at, updated_at, deleted_at, data
               FROM "{t}" WHERE id = $1 AND deleted_at IS NULL"#
        );
        let row = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    /// Filter / sort / paginate via the parameterized builder in `query`.
    async fn list(&self, table: &str, query: &DbListQuery) -> Result<Vec<Record>> {
        crate::query::run_list(&self.pool, table, query).await
    }

    async fn list_by_ids(&self, table: &str, ids: &[Uuid]) -> Result<Vec<Record>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let t = safe_table_name(table);
        let sql = format!(
            r#"SELECT id, created_at, updated_at, deleted_at, data
               FROM "{t}" WHERE id = ANY($1) AND deleted_at IS NULL"#
        );
        let rows = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
            .bind(ids)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> Result<i64> {
        if let Some(opts) = filter {
            return crate::query::run_count(&self.pool, table, opts).await;
        }
        let t = safe_table_name(table);
        let sql = format!(r#"SELECT COUNT(*)::bigint FROM "{t}" WHERE deleted_at IS NULL"#);
        let (c,): (i64,) = sqlx::query_as(AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await?;
        Ok(c)
    }

    /// Replace `data` wholesale. Partial-merge (PATCH) semantics are reconstructed
    /// by the caller, so backends needn't implement a jsonb merge operator.
    async fn update(&self, table: &str, id: Uuid, data: &Value) -> Result<Option<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"UPDATE "{t}" SET data = $2, updated_at = now()
               WHERE id = $1 AND deleted_at IS NULL
               RETURNING id, created_at, updated_at, deleted_at, data"#
        );
        let row = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
            .bind(id)
            .bind(data)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    /// Soft delete: sets `deleted_at = now()` if the row is currently live.
    async fn delete(&self, table: &str, id: Uuid) -> Result<bool> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"UPDATE "{t}" SET deleted_at = now()
               WHERE id = $1 AND deleted_at IS NULL"#
        );
        let result = sqlx::query(AssertSqlSafe(sql))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Bind `params` positionally and read column 0 of each row as jsonb. See
    /// [`run_execute`] for the binding rules.
    async fn execute(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
        run_execute(&self.pool, sql, params).await
    }

    async fn begin(&self) -> Result<Box<dyn Transaction>> {
        let tx = self.pool.begin().await?;
        Ok(Box::new(PgTransaction { tx: Some(tx) }))
    }
}

/// Concrete [`Transaction`] handle wrapping an owned sqlx transaction.
///
/// The transaction is held in an `Option` so [`Transaction::commit`] can move it
/// out by value (sqlx's `commit` consumes `self`) while keeping the object-safe
/// `&mut self` receiver. Dropping the handle without committing rolls back.
struct PgTransaction {
    tx: Option<sqlx::Transaction<'static, sqlx::Postgres>>,
}

#[async_trait]
impl Transaction for PgTransaction {
    async fn execute(&mut self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
        let conn = self
            .tx
            .as_deref_mut()
            .ok_or_else(|| DatabaseError::Backend("transaction already finished".to_owned()))?;
        run_execute(conn, sql, params).await
    }

    async fn commit(&mut self) -> Result<()> {
        self.tx
            .take()
            .ok_or_else(|| DatabaseError::Backend("transaction already finished".to_owned()))?
            .commit()
            .await?;
        Ok(())
    }
}
