//! DDL helpers and dialect-aware [`SchemaManager`] implementations.

#![allow(clippy::same_name_method)] // SchemaManager mirrors inherent Manager API
#![allow(clippy::use_self)] // inherent UFCS from trait impls must name the type

use std::fmt::Write as _;

use async_trait::async_trait;
use sqlx::{AssertSqlSafe, PgPool, SqlitePool};

use crate::db::{
    Error, Pool, RESERVED_TABLE_PREFIX, Result, STANDARD_COLUMNS, STANDARD_COLUMNS_SQLITE,
    safe_table_name,
};

/// Object-safe DDL/admin surface over a resource data table.
///
/// Implemented by [`Manager`] (Postgres) and [`SqliteManager`]. Prefer
/// [`schema_manager`] when the caller only has a [`Pool`].
#[async_trait]
pub trait SchemaManager: Send + Sync {
    /// Create the table with the standard shape if it doesn't exist.
    async fn ensure_table(&self, name: &str) -> Result<String>;

    /// Drop the table if it exists.
    async fn drop_table(&self, name: &str) -> Result<()>;

    /// Whether the table exists.
    async fn table_exists(&self, name: &str) -> Result<bool>;

    /// Whether the table exists and matches the dialect's standard columns.
    async fn table_is_current(&self, name: &str) -> Result<bool>;

    /// Create a btree index on the given columns if missing.
    async fn ensure_index(&self, table: &str, columns: &[&str], unique: bool) -> Result<String>;

    /// Create a GIN index over `data` (Postgres). On SQLite this is a no-op
    /// that returns an empty name — SQLite has no GIN equivalent here.
    async fn ensure_data_gin_index(&self, table: &str) -> Result<String>;

    /// Btree expression index on a single top-level JSON key.
    async fn ensure_data_key_index(&self, table: &str, key: &str, unique: bool) -> Result<String>;

    /// Drop the index [`Self::ensure_data_key_index`] would create.
    async fn drop_data_key_index(&self, table: &str, key: &str) -> Result<()>;

    /// Btree expression index on a nested JSON path.
    async fn ensure_data_path_index(
        &self,
        table: &str,
        path: &[&str],
        unique: bool,
    ) -> Result<String>;

    /// Index name shared by ensure/drop data-key index helpers.
    fn data_key_index_name(&self, table: &str, key: &str) -> String;
}

/// Build a dialect-appropriate [`SchemaManager`] for `pool`.
#[must_use]
pub fn schema_manager(pool: &Pool) -> Box<dyn SchemaManager> {
    match pool {
        Pool::Postgres(pg) => Box::new(Manager::new(pg.clone())),
        Pool::Sqlite(sqlite) => Box::new(SqliteManager::new(sqlite.clone())),
    }
}

/// Sanitize `name`, refusing anything that lands in Charter's own namespace.
///
/// `registry` rejects such names at validation, but `db` is reachable without
/// it — and `CREATE TABLE IF NOT EXISTS "metadata_users"` would no-op against
/// the auth table rather than fail, handing the caller its rows.
pub(crate) fn safe_resource_table(name: &str) -> Result<String> {
    let safe = safe_table_name(name);
    if safe.starts_with(RESERVED_TABLE_PREFIX) {
        return Err(Error::ReservedTableName(safe));
    }
    Ok(safe)
}

/// Escape a string for inclusion in a single-quoted Postgres literal.
/// Doubles `'` and rejects embedded NUL bytes. Used only where parameter
/// binding isn't possible (DDL expression indexes).
fn escape_sql_literal(s: &str) -> Result<String> {
    if s.is_empty() || s.contains('\0') {
        return Err(Error::InvalidJsonKey(s.to_owned()));
    }
    Ok(s.replace('\'', "''"))
}

/// SQL creating a resource's data table in the standard shape. Shared with
/// `Resources::create` so the two paths can't drift on what a data table is.
/// `safe` must already have been through `safe_table_name`.
pub(crate) fn create_table_sql(safe: &str) -> String {
    format!(
        r#"CREATE TABLE IF NOT EXISTS "{safe}" (
            id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            created_at  timestamptz NOT NULL DEFAULT now(),
            updated_at  timestamptz NOT NULL DEFAULT now(),
            deleted_at  timestamptz,
            data        jsonb NOT NULL DEFAULT '{{}}'::jsonb
        )"#
    )
}

/// SQLite variant of [`create_table_sql`]: TEXT PK/timestamps/JSON blob.
pub(crate) fn create_table_sql_sqlite(safe: &str) -> String {
    format!(
        r#"CREATE TABLE IF NOT EXISTS "{safe}" (
            id          TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
            created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
            updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
            deleted_at  TEXT,
            data        TEXT NOT NULL DEFAULT '{{}}'
        )"#
    )
}

/// Index name and the SQL creating it, for the GIN index over `data`.
/// `safe` must already have been through `safe_table_name`.
pub(crate) fn data_gin_index_sql(safe: &str) -> (String, String) {
    let index_name = safe_table_name(&format!("idx_{safe}_data_gin"));
    let sql = format!(r#"CREATE INDEX IF NOT EXISTS "{index_name}" ON "{safe}" USING GIN (data)"#);
    (index_name, sql)
}

/// Whether a field needs a btree index over its jsonb key. The single
/// definition of the rule: the CLI, the config importer, and `Fields`
/// provisioning all defer to this so they can't drift.
#[must_use]
pub const fn needs_data_key_index(sortable: bool, unique: bool, field_type: &str) -> bool {
    unique || sortable || matches!(field_type.as_bytes(), b"relation")
}

/// Index name and the SQL creating it, for the btree index over a single
/// top-level jsonb key. `table` and `key` are the raw resource/field names.
pub(crate) fn data_key_index_sql(table: &str, key: &str, unique: bool) -> Result<(String, String)> {
    let safe_table = safe_table_name(table);
    let escaped_key = escape_sql_literal(key)?;
    let index_name = Manager::data_key_index_name(table, key);
    let unique_kw = if unique { "UNIQUE " } else { "" };
    let partial = if unique {
        " WHERE deleted_at IS NULL"
    } else {
        ""
    };
    let sql = format!(
        r#"CREATE {unique_kw}INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" ((data->>'{escaped_key}')){partial}"#
    );
    Ok((index_name, sql))
}

/// SQLite variant of [`data_key_index_sql`] using `json_extract`.
pub(crate) fn data_key_index_sql_sqlite(
    table: &str,
    key: &str,
    unique: bool,
) -> Result<(String, String)> {
    let safe_table = safe_table_name(table);
    let escaped_key = escape_sql_literal(key)?;
    let index_name = Manager::data_key_index_name(table, key);
    let unique_kw = if unique { "UNIQUE " } else { "" };
    let partial = if unique {
        " WHERE deleted_at IS NULL"
    } else {
        ""
    };
    let sql = format!(
        r#"CREATE {unique_kw}INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" (json_extract(data, '$.{escaped_key}')){partial}"#
    );
    Ok((index_name, sql))
}

/// SQL dropping the index [`data_key_index_sql`] would create.
pub(crate) fn drop_data_key_index_sql(table: &str, key: &str) -> String {
    let index_name = Manager::data_key_index_name(table, key);
    format!(r#"DROP INDEX IF EXISTS "{index_name}""#)
}

/// DDL/admin surface: creating tables, dropping tables, ensuring indexes, and
/// inspecting whether a table matches the standard shape. Schema-changing
/// operations only — for row CRUD use `Client`.
#[derive(Debug, Clone)]
pub struct Manager {
    pool: PgPool,
}

impl Manager {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Create the table with the standard shape if it doesn't exist; returns
    /// the (possibly truncated) name used.
    ///
    /// # Errors
    ///
    /// [`Error::ReservedTableName`] if `name` sanitizes into Charter's own
    /// `metadata_` namespace.
    pub async fn ensure_table(&self, name: &str) -> Result<String> {
        let safe = safe_resource_table(name)?;
        sqlx::query(AssertSqlSafe(create_table_sql(&safe)))
            .execute(&self.pool)
            .await?;
        Ok(safe)
    }

    /// Drops the table, only if it exists.
    ///
    /// # Errors
    ///
    /// [`Error::ReservedTableName`] if `name` sanitizes into Charter's own
    /// `metadata_` namespace.
    pub async fn drop_table(&self, name: &str) -> Result<()> {
        let safe = safe_resource_table(name)?;
        let sql = format!(r#"DROP TABLE IF EXISTS "{safe}""#);
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(())
    }

    /// Checks if the table exists already.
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

    /// True if the table exists and every column in `STANDARD_COLUMNS` is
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
    /// Table and column names go through `safe_table_name` to keep
    /// identifiers injection-safe.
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
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    /// Create a GIN index over the entire `data` jsonb column. Speeds up
    /// containment queries (`data @> '...'`) used by `Client::find`.
    pub async fn ensure_data_gin_index(&self, table: &str) -> Result<String> {
        let safe_table = safe_table_name(table);
        let (index_name, sql) = data_gin_index_sql(&safe_table);
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    /// Btree expression index on a single top-level jsonb key extracted as
    /// text: `((data->>'key'))`. Pass `unique` to enforce uniqueness on it.
    pub async fn ensure_data_key_index(
        &self,
        table: &str,
        key: &str,
        unique: bool,
    ) -> Result<String> {
        let (index_name, sql) = data_key_index_sql(table, key, unique)?;
        if unique {
            sqlx::query(AssertSqlSafe(drop_data_key_index_sql(table, key)))
                .execute(&self.pool)
                .await?;
        }
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    /// Drops the index [`Self::ensure_data_key_index`] would create for
    /// `key`, if it exists. Safe to call whether or not the index was ever
    /// created. Pass the *resource* name; `safe_table_name` is idempotent, so
    /// a name a `Manager` method already returned works too.
    pub async fn drop_data_key_index(&self, table: &str, key: &str) -> Result<()> {
        sqlx::query(AssertSqlSafe(drop_data_key_index_sql(table, key)))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The index name [`Self::ensure_data_key_index`] and
    /// [`Self::drop_data_key_index`] both target, so a caller can name an
    /// existing index without issuing any DDL.
    #[must_use]
    pub fn data_key_index_name(table: &str, key: &str) -> String {
        let safe_table = safe_table_name(table);
        safe_table_name(&format!("idx_{safe_table}_data_{key}"))
    }

    /// Btree expression index on a nested jsonb path extracted as text.
    /// `["address", "city"]` indexes `data->'address'->>'city'`. Returns
    /// `InvalidJsonKey` if `path` is empty or any segment is empty.
    pub async fn ensure_data_path_index(
        &self,
        table: &str,
        path: &[&str],
        unique: bool,
    ) -> Result<String> {
        if path.is_empty() {
            return Err(Error::InvalidJsonKey(
                "path must have at least one segment".into(),
            ));
        }
        let safe_table = safe_table_name(table);

        // Build `data->'a'->'b'->>'leaf'`.
        let mut expr = String::from("data");
        for (i, segment) in path.iter().enumerate() {
            let escaped = escape_sql_literal(segment)?;
            let op = if i == path.len() - 1 { "->>" } else { "->" };
            #[expect(clippy::expect_used)] // invariant: write! to String never fails
            {
                write!(expr, "{op}'{escaped}'").expect("write! to String cannot fail");
            }
        }

        let suffix = path.join("_");
        let index_name = safe_table_name(&format!("idx_{safe_table}_data_{suffix}"));
        let unique_kw = if unique { "UNIQUE " } else { "" };
        let sql = format!(
            r#"CREATE {unique_kw}INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" (({expr}))"#
        );
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }
}

#[async_trait]
impl SchemaManager for Manager {
    async fn ensure_table(&self, name: &str) -> Result<String> {
        Manager::ensure_table(self, name).await
    }

    async fn drop_table(&self, name: &str) -> Result<()> {
        Manager::drop_table(self, name).await
    }

    async fn table_exists(&self, name: &str) -> Result<bool> {
        Manager::table_exists(self, name).await
    }

    async fn table_is_current(&self, name: &str) -> Result<bool> {
        Manager::table_is_current(self, name).await
    }

    async fn ensure_index(&self, table: &str, columns: &[&str], unique: bool) -> Result<String> {
        Manager::ensure_index(self, table, columns, unique).await
    }

    async fn ensure_data_gin_index(&self, table: &str) -> Result<String> {
        Manager::ensure_data_gin_index(self, table).await
    }

    async fn ensure_data_key_index(&self, table: &str, key: &str, unique: bool) -> Result<String> {
        Manager::ensure_data_key_index(self, table, key, unique).await
    }

    async fn drop_data_key_index(&self, table: &str, key: &str) -> Result<()> {
        Manager::drop_data_key_index(self, table, key).await
    }

    async fn ensure_data_path_index(
        &self,
        table: &str,
        path: &[&str],
        unique: bool,
    ) -> Result<String> {
        Manager::ensure_data_path_index(self, table, path, unique).await
    }

    fn data_key_index_name(&self, table: &str, key: &str) -> String {
        Manager::data_key_index_name(table, key)
    }
}

/// SQLite DDL/admin surface, parallel to [`Manager`].
#[derive(Debug, Clone)]
pub struct SqliteManager {
    pool: SqlitePool,
}

impl SqliteManager {
    pub const fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

#[async_trait]
impl SchemaManager for SqliteManager {
    async fn ensure_table(&self, name: &str) -> Result<String> {
        let safe = safe_resource_table(name)?;
        sqlx::query(AssertSqlSafe(create_table_sql_sqlite(&safe)))
            .execute(&self.pool)
            .await?;
        Ok(safe)
    }

    async fn drop_table(&self, name: &str) -> Result<()> {
        let safe = safe_resource_table(name)?;
        let sql = format!(r#"DROP TABLE IF EXISTS "{safe}""#);
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(())
    }

    async fn table_exists(&self, name: &str) -> Result<bool> {
        let safe = safe_table_name(name);
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                 SELECT 1 FROM sqlite_master
                 WHERE type = 'table' AND name = ?
             )",
        )
        .bind(&safe)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }

    async fn table_is_current(&self, name: &str) -> Result<bool> {
        use sqlx::Row;

        let safe = safe_table_name(name);
        let info_rows = sqlx::query(AssertSqlSafe(format!(r#"PRAGMA table_info("{safe}")"#)))
            .fetch_all(&self.pool)
            .await?;
        if info_rows.is_empty() {
            return Ok(false);
        }

        let mut columns: Vec<(String, String)> = Vec::with_capacity(info_rows.len());
        for row in &info_rows {
            let col_name: String = row.try_get("name")?;
            let col_type: String = row.try_get("type")?;
            columns.push((col_name, col_type));
        }

        for (expected_col, expected_ty) in STANDARD_COLUMNS_SQLITE {
            let Some((_, actual)) = columns.iter().find(|(c, _)| c == expected_col) else {
                return Ok(false);
            };
            // SQLite type names are case-insensitive; normalize for compare.
            if !actual.eq_ignore_ascii_case(expected_ty) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn ensure_index(&self, table: &str, columns: &[&str], unique: bool) -> Result<String> {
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
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    async fn ensure_data_gin_index(&self, _table: &str) -> Result<String> {
        // No GIN on SQLite; empty name signals the no-op to callers.
        Ok(String::new())
    }

    async fn ensure_data_key_index(&self, table: &str, key: &str, unique: bool) -> Result<String> {
        let (index_name, sql) = data_key_index_sql_sqlite(table, key, unique)?;
        if unique {
            sqlx::query(AssertSqlSafe(drop_data_key_index_sql(table, key)))
                .execute(&self.pool)
                .await?;
        }
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    async fn drop_data_key_index(&self, table: &str, key: &str) -> Result<()> {
        sqlx::query(AssertSqlSafe(drop_data_key_index_sql(table, key)))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn ensure_data_path_index(
        &self,
        table: &str,
        path: &[&str],
        unique: bool,
    ) -> Result<String> {
        if path.is_empty() {
            return Err(Error::InvalidJsonKey(
                "path must have at least one segment".into(),
            ));
        }
        let safe_table = safe_table_name(table);

        // json_extract(data, '$.a.b.leaf')
        let mut json_path = String::from("$");
        for segment in path {
            let escaped = escape_sql_literal(segment)?;
            #[expect(clippy::expect_used)] // invariant: write! to String never fails
            {
                write!(json_path, ".{escaped}").expect("write! to String cannot fail");
            }
        }

        let suffix = path.join("_");
        let index_name = safe_table_name(&format!("idx_{safe_table}_data_{suffix}"));
        let unique_kw = if unique { "UNIQUE " } else { "" };
        let sql = format!(
            r#"CREATE {unique_kw}INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" (json_extract(data, '{json_path}'))"#
        );
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    fn data_key_index_name(&self, table: &str, key: &str) -> String {
        Manager::data_key_index_name(table, key)
    }
}

#[cfg(test)]
mod tests {
    use super::{Manager, data_key_index_sql_sqlite, escape_sql_literal};

    // `ensure_data_key_index`/`drop_data_key_index` both delegate to
    // `data_key_index_name`, so pinning its output guards against them ever
    // computing different names for the same `(table, key)` pair.
    #[test]
    fn ensure_and_drop_compute_the_same_index_name() {
        assert_eq!(
            Manager::data_key_index_name("posts", "slug"),
            "idx_posts_data_slug"
        );
    }

    #[test]
    fn sqlite_data_key_index_uses_json_extract() {
        let (name, sql) = data_key_index_sql_sqlite("posts", "slug", false).unwrap();
        assert_eq!(name, "idx_posts_data_slug");
        assert!(sql.contains("json_extract(data, '$.slug')"), "{sql}");
        assert!(!sql.contains("->>"), "{sql}");
    }

    #[test]
    fn refuses_ddl_on_charters_own_namespace() {
        let err = super::safe_resource_table("metadata_users").expect_err("reserved");
        assert!(matches!(err, crate::db::Error::ReservedTableName(ref n) if n == "metadata_users"));
        assert!(super::safe_resource_table("posts").is_ok());
    }

    #[test]
    fn escapes_single_quotes() {
        assert_eq!(escape_sql_literal("o'brien").unwrap(), "o''brien");
    }

    #[test]
    fn passes_through_normal_keys() {
        assert_eq!(escape_sql_literal("email").unwrap(), "email");
        assert_eq!(escape_sql_literal("first-name").unwrap(), "first-name");
    }

    #[test]
    fn rejects_nul_byte() {
        assert!(escape_sql_literal("ev\0il").is_err());
    }

    #[test]
    fn rejects_empty() {
        assert!(escape_sql_literal("").is_err());
    }
}
