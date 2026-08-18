use std::cmp::Ordering;

use sqlx::{AssertSqlSafe, PgPool};

use crate::Result;
use crate::auth::schema as auth_schema;
use crate::queue::schema as queue_schema;

/// The schema shape this build knows how to create.
///
/// Bump it whenever a table's columns change. The DDL is all `IF NOT EXISTS`,
/// so a changed table would otherwise be skipped silently on a database that
/// already has it; this turns that into a startup error instead.
///
/// v4: `accounts` gained `UNIQUE(provider_id, account_id)`
/// (`uq_accounts_provider_account`), replacing the old non-unique
/// `idx_accounts_provider`. A deployment carrying duplicate
/// `(provider_id, account_id)` rows from before this version must dedupe
/// them by hand first — the unique index can't build over duplicates.
pub const SCHEMA_VERSION: i32 = 4;

/// How an existing database compares to [`SCHEMA_VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaState {
    /// Empty. Safe to create from scratch.
    Fresh,
    /// Up to date.
    Current,
    /// Built by an older Charter. `found` is `None` if it predates versioning.
    Stale { found: Option<i32> },
    /// Built by a newer Charter. Downgrading isn't supported.
    Newer { found: i32 },
}

/// Compare the database against [`SCHEMA_VERSION`], changing nothing.
pub async fn schema_state(pool: &PgPool) -> Result<SchemaState> {
    // Has to be its own query: naming a table that doesn't exist fails before
    // any guard in the same statement could skip it.
    if table_exists(pool, "schema_meta").await? {
        let found: Option<i32> =
            sqlx::query_scalar("SELECT version FROM schema_meta WHERE singleton")
                .fetch_optional(pool)
                .await?;

        // An empty marker table means setup died halfway. Rebuild, don't
        // treat it as a fresh database.
        let Some(found) = found else {
            return Ok(SchemaState::Stale { found: None });
        };

        return Ok(match found.cmp(&SCHEMA_VERSION) {
            Ordering::Equal => SchemaState::Current,
            Ordering::Less => SchemaState::Stale { found: Some(found) },
            Ordering::Greater => SchemaState::Newer { found },
        });
    }

    // No marker: either empty, or older than the marker itself. Every Charter
    // schema has always had `users`, so use it to tell them apart.
    Ok(if table_exists(pool, "users").await? {
        SchemaState::Stale { found: None }
    } else {
        SchemaState::Fresh
    })
}

/// Whether `public.{name}` exists, resolved the same way the DDL does.
async fn table_exists(pool: &PgPool, name: &str) -> Result<bool> {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(format!("public.{name}"))
        .fetch_one(pool)
        .await
        .map_err(Into::into)
}

/// Create every Charter-managed table, then record [`SCHEMA_VERSION`]. Safe to
/// run repeatedly.
///
/// # Errors
///
/// Refuses a database built by a different Charter version, since the DDL would
/// half-apply and fail later with a confusing missing-column error. Rebuild it
/// with [`reset_schema`].
pub async fn ensure_schema(pool: &PgPool, modules: &[&[&str]]) -> Result<()> {
    match schema_state(pool).await? {
        SchemaState::Fresh | SchemaState::Current => {}
        SchemaState::Stale { found } => {
            let describe = found.map_or_else(
                || "predates the schema version marker".to_owned(),
                |v| format!("is at schema version {v}"),
            );
            return Err(incompatible(&format!(
                "database {describe}, but this build of Charter expects version \
                 {SCHEMA_VERSION}. Charter has no incremental migrations; rebuild \
                 the schema with `charter migrate --reset` (this drops all \
                 Charter-managed tables and their data)."
            )));
        }
        SchemaState::Newer { found } => {
            return Err(incompatible(&format!(
                "database is at schema version {found}, which is newer than this \
                 build of Charter (version {SCHEMA_VERSION}). Downgrading is not \
                 supported; run a matching or newer Charter build."
            )));
        }
    }

    ensure_registry(pool).await?;
    ensure_webhooks(pool).await?;
    auth_schema::ensure_schema(pool).await?;
    queue_schema::ensure_schema(pool).await?;
    apply_statements(pool, modules).await?;
    stamp_version(pool).await?;
    Ok(())
}

/// Drop every Charter-managed table and build it again.
///
/// **Destructive** — all data in those tables is lost. Charter has no
/// incremental migrations, so this is how the schema moves forward.
pub async fn reset_schema(
    pool: &PgPool,
    modules: &[&[&str]],
    drop_modules: &[&[&str]],
) -> Result<()> {
    drop_schema(pool, drop_modules).await?;
    sqlx::query("DROP TABLE IF EXISTS schema_meta CASCADE")
        .execute(pool)
        .await?;
    ensure_schema(pool, modules).await
}

/// A version mismatch has no error variant of its own, since adding one would
/// make every caller in the workspace handle a startup-only case.
fn incompatible(message: &str) -> crate::Error {
    crate::Error::Sqlx(sqlx::Error::Protocol(message.to_owned()))
}

/// Record [`SCHEMA_VERSION`]. The `singleton` key only accepts `true`, so the
/// table can never hold more than one row.
async fn stamp_version(pool: &PgPool) -> Result<()> {
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS schema_meta (
            singleton   boolean PRIMARY KEY DEFAULT true CHECK (singleton),
            version     integer NOT NULL,
            updated_at  timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r"INSERT INTO schema_meta (singleton, version) VALUES (true, $1)
          ON CONFLICT (singleton)
          DO UPDATE SET version = $1, updated_at = now()",
    )
    .bind(SCHEMA_VERSION)
    .execute(pool)
    .await?;
    Ok(())
}

/// Drop every charter-managed table (registry + auth + queue).
///
/// Used by tests and `charter config reset`. `modules` is the matching teardown
/// DDL for domain crates (e.g. `ledger::DROP_STATEMENTS`); it runs first, before
/// the core tables, in case a module table references one of them.
pub async fn drop_schema(pool: &PgPool, modules: &[&[&str]]) -> Result<()> {
    apply_statements(pool, modules).await?;
    queue_schema::drop_schema(pool).await?;
    auth_schema::drop_schema(pool).await?;
    drop_webhooks(pool).await?;
    drop_registry(pool).await?;
    Ok(())
}

/// Execute each module's DDL statements in order. SQL is owned (`AssertSqlSafe`)
/// because a `&Pool` executor future is `'static`, so a borrowed `&str` can't
/// be passed through.
async fn apply_statements(pool: &PgPool, modules: &[&[&str]]) -> Result<()> {
    for &module in modules {
        for &sql in module {
            sqlx::query(AssertSqlSafe(sql.to_owned()))
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

async fn ensure_registry(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS resources (
            id                     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name                   text NOT NULL UNIQUE,
            description            text,
            enabled                boolean NOT NULL DEFAULT true,
            read_only              boolean NOT NULL DEFAULT false,
            allow_anonymous_access boolean NOT NULL DEFAULT false,
            created_at             timestamptz NOT NULL DEFAULT now(),
            updated_at             timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS permissions (
            id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id  uuid NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
            role         text NOT NULL,
            action       text NOT NULL,
            fields       jsonb NOT NULL DEFAULT '[]'::jsonb,
            filters      jsonb,
            checks       jsonb,
            created_at   timestamptz NOT NULL DEFAULT now(),
            updated_at   timestamptz NOT NULL DEFAULT now(),
            UNIQUE (resource_id, role, action)
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS fields (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id     uuid NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
            name            text NOT NULL,
            field_type      text NOT NULL,
            required        boolean NOT NULL DEFAULT false,
            sortable        boolean NOT NULL DEFAULT false,
            searchable      boolean NOT NULL DEFAULT false,
            is_unique       boolean NOT NULL DEFAULT false,
            display_name    text,
            description     text,
            content_type    text,
            default_value   jsonb,
            enum_values     jsonb,
            validations     jsonb,
            generated_from  jsonb,
            relations       jsonb,
            created_at      timestamptz NOT NULL DEFAULT now(),
            updated_at      timestamptz NOT NULL DEFAULT now(),
            UNIQUE (resource_id, name)
        )",
    )
    .execute(&mut *tx)
    .await?;

    for sql in [
        "CREATE INDEX IF NOT EXISTS idx_permissions_resource_id ON permissions (resource_id)",
        "CREATE INDEX IF NOT EXISTS idx_permissions_role ON permissions (role)",
        "CREATE INDEX IF NOT EXISTS idx_permissions_lookup ON permissions (resource_id, role, action)",
        "CREATE INDEX IF NOT EXISTS idx_fields_resource_id ON fields (resource_id)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

async fn drop_registry(pool: &PgPool) -> Result<()> {
    for sql in [
        "DROP TABLE IF EXISTS fields CASCADE",
        "DROP TABLE IF EXISTS permissions CASCADE",
        "DROP TABLE IF EXISTS resources CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}

/// Create the `webhooks` table backing the `/v1/metadata/webhooks` admin
/// surface. No foreign keys, so it can be created in any order relative to
/// the registry tables.
async fn ensure_webhooks(pool: &PgPool) -> Result<()> {
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS webhooks (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name           text NOT NULL UNIQUE,
            url            text NOT NULL,
            event_pattern  text NOT NULL,
            enabled        boolean NOT NULL DEFAULT true,
            headers        jsonb,
            retry_config   jsonb,
            field_ids      jsonb,
            secret         text,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(pool)
    .await?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_webhooks_enabled ON webhooks (enabled)")
        .execute(pool)
        .await?;
    Ok(())
}

async fn drop_webhooks(pool: &PgPool) -> Result<()> {
    sqlx::query("DROP TABLE IF EXISTS webhooks CASCADE")
        .execute(pool)
        .await?;
    Ok(())
}
