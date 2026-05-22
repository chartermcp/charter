use sqlx::PgPool;

use crate::{Result, STANDARD_COLUMNS, safe_table_name};

/// DDL/admin surface: creating tables, dropping tables, ensuring indexes,
/// and inspecting whether a table matches the standard shape.
///
/// `Manager` performs schema-changing operations only. For row CRUD use
/// `Client`. Both share the same `PgPool` (clone it — it's an `Arc` inside).
#[derive(Debug, Clone)]
pub struct Manager {
    pool: PgPool,
}

impl Manager {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Create the table with the standard shape if it doesn't exist.
    /// Returns the (possibly truncated) table name that was used.
    pub async fn ensure_table(&self, name: &str) -> Result<String> {
        let safe = safe_table_name(name);
        let sql = format!(
            r#"CREATE TABLE IF NOT EXISTS "{safe}" (
                id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
                created_at  timestamptz NOT NULL DEFAULT now(),
                updated_at  timestamptz NOT NULL DEFAULT now(),
                deleted_at  timestamptz,
                data        jsonb NOT NULL DEFAULT '{{}}'::jsonb
            )"#
        );
        sqlx::query(&sql).execute(&self.pool).await?;
        Ok(safe)
    }

    pub async fn drop_table(&self, name: &str) -> Result<()> {
        let safe = safe_table_name(name);
        let sql = format!(r#"DROP TABLE IF EXISTS "{safe}""#);
        sqlx::query(&sql).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn table_exists(&self, name: &str) -> Result<bool> {
        let safe = safe_table_name(name);
        let (exists,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (
                 SELECT 1 FROM information_schema.tables
                 WHERE table_schema = current_schema()
                   AND table_name = $1
             )",
        )
        .bind(&safe)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }

    /// True iff the table exists and every column in `STANDARD_COLUMNS` is
    /// present with the expected data type.
    pub async fn table_is_current(&self, name: &str) -> Result<bool> {
        let safe = safe_table_name(name);
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT column_name, data_type
             FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND table_name = $1",
        )
        .bind(&safe)
        .fetch_all(&self.pool)
        .await?;

        if rows.is_empty() {
            return Ok(false);
        }
        for (expected_col, expected_ty) in STANDARD_COLUMNS {
            let Some((_, actual)) = rows.iter().find(|(c, _)| c == expected_col) else {
                return Ok(false);
            };
            if actual != expected_ty {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Create a btree index on the given columns if it doesn't already exist.
    /// Both the table name and every column name are passed through
    /// `safe_table_name` to keep identifiers injection-safe; the index name is
    /// derived deterministically from those inputs.
    pub async fn ensure_index(
        &self,
        table: &str,
        columns: &[&str],
        unique: bool,
    ) -> Result<String> {
        let safe_table = safe_table_name(table);
        let safe_cols: Vec<String> = columns.iter().map(|c| safe_table_name(c)).collect();
        let cols_quoted = safe_cols
            .iter()
            .map(|c| format!(r#""{c}""#))
            .collect::<Vec<_>>()
            .join(", ");
        let index_name = safe_table_name(&format!("idx_{safe_table}_{}", safe_cols.join("_")));
        let unique_kw = if unique { "UNIQUE " } else { "" };
        let sql = format!(
            r#"CREATE {unique_kw}INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" ({cols_quoted})"#
        );
        sqlx::query(&sql).execute(&self.pool).await?;
        Ok(index_name)
    }

    /// Create a GIN index over the `data` jsonb column. Speeds up containment
    /// queries (`data @> '...'`) used by `Client::find`.
    pub async fn ensure_data_gin_index(&self, table: &str) -> Result<String> {
        let safe_table = safe_table_name(table);
        let index_name = safe_table_name(&format!("idx_{safe_table}_data_gin"));
        let sql = format!(
            r#"CREATE INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" USING GIN (data)"#
        );
        sqlx::query(&sql).execute(&self.pool).await?;
        Ok(index_name)
    }
}
