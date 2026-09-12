use sqlx::{AssertSqlSafe, PgPool};

use crate::Result;
use crate::auth::schema as auth_schema;
use crate::queue::schema as queue_schema;

/// Create every Charter-managed table. Safe to run repeatedly.
///
/// The DDL is all `CREATE TABLE IF NOT EXISTS`, so this fills in what's
/// missing but leaves an existing table alone even if its shape has since
/// changed. Moving an existing database to a new schema means running
/// `charter migrate --reset`, which calls [`reset_schema`].
pub async fn ensure_schema(pool: &PgPool, modules: &[&[&str]]) -> Result<()> {
    ensure_registry(pool).await?;
    ensure_webhooks(pool).await?;
    auth_schema::ensure_schema(pool).await?;
    queue_schema::ensure_schema(pool).await?;
    apply_statements(pool, modules).await?;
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
    ensure_schema(pool, modules).await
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
        r"CREATE TABLE IF NOT EXISTS metadata_resources (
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
        r"CREATE TABLE IF NOT EXISTS metadata_permissions (
            id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id  uuid NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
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
        r"CREATE TABLE IF NOT EXISTS metadata_fields (
            id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name         text NOT NULL UNIQUE,
            field_type   text NOT NULL,
            display_name text,
            description  text,
            content_type text,
            enum_values  jsonb,
            relations    jsonb,
            created_at   timestamptz NOT NULL DEFAULT now(),
            updated_at   timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_resource_fields (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id    uuid NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
            field_id       uuid NOT NULL REFERENCES metadata_fields(id) ON DELETE RESTRICT,
            required       boolean NOT NULL DEFAULT false,
            sortable       boolean NOT NULL DEFAULT false,
            searchable     boolean NOT NULL DEFAULT false,
            is_unique      boolean NOT NULL DEFAULT false,
            default_value  jsonb,
            validations    jsonb,
            generated_from jsonb,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now(),
            UNIQUE (resource_id, field_id)
        )",
    )
    .execute(&mut *tx)
    .await?;

    for sql in [
        "CREATE INDEX IF NOT EXISTS metadata_idx_permissions_resource_id ON metadata_permissions (resource_id)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_permissions_role ON metadata_permissions (role)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_permissions_lookup ON metadata_permissions (resource_id, role, action)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_resource_fields_resource_id ON metadata_resource_fields (resource_id)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_resource_fields_field_id ON metadata_resource_fields (field_id)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

async fn drop_registry(pool: &PgPool) -> Result<()> {
    for sql in [
        "DROP TABLE IF EXISTS metadata_resource_fields CASCADE",
        "DROP TABLE IF EXISTS metadata_fields CASCADE",
        "DROP TABLE IF EXISTS metadata_permissions CASCADE",
        "DROP TABLE IF EXISTS metadata_resources CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}

/// Create the `webhooks` table backing the `/registry/webhooks` admin
/// surface. No foreign keys, so it can be created in any order relative to
/// the registry tables.
async fn ensure_webhooks(pool: &PgPool) -> Result<()> {
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_webhooks (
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

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS metadata_idx_webhooks_enabled ON metadata_webhooks (enabled)",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn drop_webhooks(pool: &PgPool) -> Result<()> {
    sqlx::query("DROP TABLE IF EXISTS metadata_webhooks CASCADE")
        .execute(pool)
        .await?;
    Ok(())
}
