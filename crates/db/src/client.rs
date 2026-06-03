use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::query::{self, DbListQuery};
use crate::{Record, Result, safe_table_name};

/// DML surface: insert / select / update / delete against tables in the
/// standard shape. `Client` never mutates the schema — use `Manager` for that.
///
/// All read/update/delete operations transparently filter out soft-deleted
/// rows (`deleted_at IS NULL`). Use `restore` or `hard_delete` to operate on
/// soft-deleted rows directly.
#[derive(Debug, Clone)]
pub struct Client {
    pool: PgPool,
}

impl Client {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Round-trip a trivial `SELECT 1` to confirm the pool can reach Postgres.
    /// Backs the `/readyz` readiness probe; touches no tables so it works
    /// before any schema exists.
    pub async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Creates a new record in the table, returning the inserted row. Validation
    /// should be performed outside of this call.
    pub async fn insert(&self, table: &str, data: &Value) -> Result<Record> {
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

    /// Retrieves a record by its ID, only if it exists and is not deleted. There
    /// is not a way to currently retrieve a deleted record.
    pub async fn get(&self, table: &str, id: Uuid) -> Result<Option<Record>> {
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

    /// Lists all records in the table, excluding deleted ones, with pagination.
    pub async fn list(&self, table: &str, limit: i64, offset: i64) -> Result<Vec<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"SELECT id, created_at, updated_at, deleted_at, data
               FROM "{t}" WHERE deleted_at IS NULL
               ORDER BY created_at DESC LIMIT $1 OFFSET $2"#
        );
        let rows = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    /// List with structured filters / sort / pagination. Field names in
    /// `opts` are inlined into the SQL after a strict identifier check;
    /// values bind as parameters via `sqlx::QueryBuilder`.
    pub async fn list_filtered(&self, table: &str, opts: &DbListQuery) -> Result<Vec<Record>> {
        query::run_list(&self.pool, table, opts).await
    }

    /// Count rows matching the filters in `opts`, ignoring `limit`/`offset`/`sort`.
    /// Pairs with `list_filtered` to populate JSON:API `meta.total` for paged
    /// list responses.
    pub async fn count_filtered(&self, table: &str, opts: &DbListQuery) -> Result<i64> {
        query::run_count(&self.pool, table, opts).await
    }

    /// Bulk-fetch rows by primary id (soft-deleted rows excluded). The
    /// returned `Vec` length MAY be less than `ids.len()` — missing or
    /// soft-deleted rows are silently dropped, and callers must tolerate
    /// gaps when correlating back to the input set.
    pub async fn list_by_ids(&self, table: &str, ids: &[Uuid]) -> Result<Vec<Record>> {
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

    /// Match rows whose `data` contains `filter` (jsonb `@>`).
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

    /// Replace `data` wholesale.
    pub async fn update(&self, table: &str, id: Uuid, data: &Value) -> Result<Option<Record>> {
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

    /// Shallow-merge `partial` into `data` (jsonb `||`). Top-level keys in
    /// `partial` overwrite the existing values; other keys are preserved.
    pub async fn patch(&self, table: &str, id: Uuid, partial: &Value) -> Result<Option<Record>> {
        let t = safe_table_name(table);
        let sql = format!(
            r#"UPDATE "{t}" SET data = data || $2, updated_at = now()
               WHERE id = $1 AND deleted_at IS NULL
               RETURNING id, created_at, updated_at, deleted_at, data"#
        );
        let row = sqlx::query_as::<_, Record>(AssertSqlSafe(sql))
            .bind(id)
            .bind(partial)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    /// Soft delete: sets `deleted_at = now()` if the row is currently live.
    /// Returns whether a row was affected.
    pub async fn delete(&self, table: &str, id: Uuid) -> Result<bool> {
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

    pub async fn count(&self, table: &str) -> Result<i64> {
        let t = safe_table_name(table);
        let sql = format!(r#"SELECT COUNT(*)::bigint FROM "{t}" WHERE deleted_at IS NULL"#);
        let (c,): (i64,) = sqlx::query_as(AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await?;
        Ok(c)
    }
}
