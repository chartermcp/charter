//! DDL helpers and [`SchemaManager`] for Postgres resource tables.

#![allow(clippy::same_name_method)] // SchemaManager mirrors inherent Manager API
#![allow(clippy::use_self)] // inherent UFCS from trait impls must name the type

use std::fmt::Write as _;

use async_trait::async_trait;
use sqlx::{AssertSqlSafe, PgPool};

use crate::db::{Error, Pool, RESERVED_TABLE_PREFIX, Result, STANDARD_COLUMNS, safe_table_name};

/// Object-safe DDL/admin surface over a resource data table.
///
/// Implemented by [`Manager`]. Prefer [`schema_manager`] when the caller only
/// has a [`Pool`].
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

    /// Create a GIN index over `data`.
    async fn ensure_data_gin_index(&self, table: &str) -> Result<String>;

    /// Btree expression index on a single top-level JSON key.
    async fn ensure_data_key_index(&self, table: &str, key: &str, unique: bool) -> Result<String>;

    /// Drop the index [`Self::ensure_data_key_index`] would create.
    async fn drop_data_key_index(&self, table: &str, key: &str) -> Result<()>;

    /// Partial unique btree on several top-level jsonb keys (compound unique).
    async fn ensure_compound_data_key_index(
        &self,
        table: &str,
        keys: &[&str],
        unique: bool,
    ) -> Result<String>;

    /// Btree expression index on a nested JSON path.
    async fn ensure_data_path_index(
        &self,
        table: &str,
        path: &[&str],
        unique: bool,
    ) -> Result<String>;

    /// Create a `rel_` junction table in the standard resource shape.
    async fn ensure_junction_table(&self, name: &str) -> Result<String>;

    /// Partial unique index on a junction pair of jsonb FK keys.
    async fn ensure_junction_pair_unique(
        &self,
        table: &str,
        left_key: &str,
        right_key: &str,
    ) -> Result<String>;

    /// Index name shared by ensure/drop data-key index helpers.
    fn data_key_index_name(&self, table: &str, key: &str) -> String;
}

/// Build a [`SchemaManager`] for `pool`.
#[must_use]
pub fn schema_manager(pool: &Pool) -> Box<dyn SchemaManager> {
    Box::new(Manager::new(pool.as_postgres().clone()))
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
///
/// Relation fields that store a local FK (`many-to-one` / `one-to-one`) still
/// pass `field_type = "relation"` here; callers must skip virtual
/// (`one-to-many` / `many-to-many`) relations via
/// [`crate::db::relation_needs_data_key_index`] before calling this.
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

    /// Create a many-to-many junction table in the standard resource shape.
    ///
    /// `name` must already use [`RELATION_JUNCTION_PREFIX`]; user resources
    /// cannot claim that prefix.
    pub async fn ensure_junction_table(&self, name: &str) -> Result<String> {
        let safe = safe_table_name(name);
        if !safe.starts_with(crate::db::RELATION_JUNCTION_PREFIX) {
            return Err(Error::Internal(format!(
                "junction table `{safe}` must start with `{}`",
                crate::db::RELATION_JUNCTION_PREFIX
            )));
        }
        if safe.starts_with(RESERVED_TABLE_PREFIX) {
            return Err(Error::ReservedTableName(safe));
        }
        sqlx::query(AssertSqlSafe(create_table_sql(&safe)))
            .execute(&self.pool)
            .await?;
        Ok(safe)
    }

    /// Partial unique index on two jsonb FK keys of a junction table.
    pub async fn ensure_junction_pair_unique(
        &self,
        table: &str,
        left_key: &str,
        right_key: &str,
    ) -> Result<String> {
        let safe_table = safe_table_name(table);
        let left = escape_sql_literal(left_key)?;
        let right = escape_sql_literal(right_key)?;
        let index_name =
            safe_table_name(&format!("idx_{safe_table}_{left_key}_{right_key}_unique"));
        let sql = format!(
            r#"CREATE UNIQUE INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" ((data->>'{left}'), (data->>'{right}')) WHERE deleted_at IS NULL"#
        );
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
    }

    /// Partial unique (or non-unique) btree on several top-level jsonb keys.
    ///
    /// Used for per-owner uniqueness (`name` + `user_id`). `keys` must be
    /// non-empty; each key is whitelist-checked like a single data-key index.
    pub async fn ensure_compound_data_key_index(
        &self,
        table: &str,
        keys: &[&str],
        unique: bool,
    ) -> Result<String> {
        if keys.is_empty() {
            return Err(Error::InvalidJsonKey(
                "compound index needs at least one key".into(),
            ));
        }
        let safe_table = safe_table_name(table);
        let mut exprs = Vec::with_capacity(keys.len());
        let mut name_parts = Vec::with_capacity(keys.len());
        for key in keys {
            let escaped = escape_sql_literal(key)?;
            exprs.push(format!("(data->>'{escaped}')"));
            name_parts.push((*key).to_owned());
        }
        let index_name = safe_table_name(&format!(
            "idx_{safe_table}_data_{}_unique",
            name_parts.join("_")
        ));
        let unique_kw = if unique { "UNIQUE " } else { "" };
        let partial = if unique {
            " WHERE deleted_at IS NULL"
        } else {
            ""
        };
        let sql = format!(
            r#"CREATE {unique_kw}INDEX IF NOT EXISTS "{index_name}" ON "{safe_table}" ({exprs}){partial}"#,
            exprs = exprs.join(", ")
        );
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await?;
        Ok(index_name)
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

    async fn ensure_compound_data_key_index(
        &self,
        table: &str,
        keys: &[&str],
        unique: bool,
    ) -> Result<String> {
        Manager::ensure_compound_data_key_index(self, table, keys, unique).await
    }

    async fn ensure_data_path_index(
        &self,
        table: &str,
        path: &[&str],
        unique: bool,
    ) -> Result<String> {
        Manager::ensure_data_path_index(self, table, path, unique).await
    }

    async fn ensure_junction_table(&self, name: &str) -> Result<String> {
        Manager::ensure_junction_table(self, name).await
    }

    async fn ensure_junction_pair_unique(
        &self,
        table: &str,
        left_key: &str,
        right_key: &str,
    ) -> Result<String> {
        Manager::ensure_junction_pair_unique(self, table, left_key, right_key).await
    }

    fn data_key_index_name(&self, table: &str, key: &str) -> String {
        Manager::data_key_index_name(table, key)
    }
}

#[cfg(test)]
mod tests {
    use super::{Manager, escape_sql_literal};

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
    fn compound_unique_index_name_differs_from_single_key() {
        // uniqueWith creates a differently named index; without an explicit
        // DROP of the single-key UNIQUE, both indexes coexist.
        let single = Manager::data_key_index_name("tags", "name");
        let compound = crate::db::safe_table_name(&format!(
            "idx_{}_data_{}_unique",
            crate::db::safe_table_name("tags"),
            ["name", "user_id"].join("_")
        ));
        assert_ne!(single, compound);
        assert_eq!(single, "idx_tags_data_name");
        assert_eq!(compound, "idx_tags_data_name_user_id_unique");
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
