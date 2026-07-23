use sqlx::{AssertSqlSafe, PgPool};

use crate::Result;
use crate::auth::schema as auth_schema;
use crate::queue::schema as queue_schema;

/// Create every snaapi-managed table (registry + auth) and its indexes if
/// they don't already exist. Safe to call repeatedly — the runtime entry
/// point invoked by `snaapi serve` and `snaapi import`.
///
/// `modules` is a list of per-crate DDL statement lists owned by domain crates
/// that live *above* `db` in the dependency graph (e.g. `ledger::STATEMENTS`)
/// and therefore can't be referenced from here without a cycle. Each statement
/// must be idempotent (`CREATE … IF NOT EXISTS`); they run after the core
/// schema, so they may reference the registry tables. Pass `&[]` when a caller
/// only needs the core tables (e.g. queue-only tests).
///
/// Layout:
///   - Registry tables (`resources`, `permissions`, `fields`) describe the
///     user-defined resources. `resources` is the parent; `permissions` and
///     `fields` each carry a `resource_id` foreign key with `ON DELETE CASCADE`.
///   - The `webhooks` table backs the admin webhooks surface; it has no FKs.
///   - Auth tables (`user`, `session`, `account`, …) match Better Auth's
///     defaults column-for-column.
///   - The `setup` singleton records the first-run installation state. It
///     carries an `installed_by` FK into `users`, so it is created last,
///     after the auth schema exists.
pub async fn ensure_schema(pool: &PgPool, modules: &[&[&str]]) -> Result<()> {
    ensure_registry(pool).await?;
    ensure_webhooks(pool).await?;
    auth_schema::ensure_schema(pool).await?;
    queue_schema::ensure_schema(pool).await?;
    ensure_setup(pool).await?;
    apply_statements(pool, modules).await?;
    Ok(())
}

/// Drop every snaapi-managed table (registry + auth + queue + setup). Used by
/// tests and `snaapi config reset`. Cascades remove FK-dependent rows.
///
/// `modules` is the matching teardown DDL for domain crates (e.g.
/// `ledger::DROP_STATEMENTS`); it runs first, before the core tables, in case a
/// module table references one of them.
pub async fn drop_schema(pool: &PgPool, modules: &[&[&str]]) -> Result<()> {
    apply_statements(pool, modules).await?;
    drop_setup(pool).await?;
    queue_schema::drop_schema(pool).await?;
    auth_schema::drop_schema(pool).await?;
    drop_webhooks(pool).await?;
    drop_registry(pool).await?;
    Ok(())
}

/// Execute each module's DDL statements in order. The SQL is owned
/// (`AssertSqlSafe`) because a `&Pool` executor future is `'static`, so a
/// borrowed `&str` of non-`'static` lifetime can't be passed through.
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

/// Create the `webhooks` table that backs the `/v1/metadata/webhooks` admin
/// surface (and the `webhooks.deliver` queue job). It has no foreign keys, so
/// it can be created in any order relative to the registry tables. The `secret`
/// column is read back only by the delivery job for HMAC signing.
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

/// Create the `setup` singleton table that records the first-run installation
/// flow behind `/v1/metadata/setup`. `installed_by` references the first admin
/// in `users`, so this must run after the auth schema exists.
///
/// Singleton invariant: the partial unique index `_setup_singleton` indexes the
/// constant expression `(true)`, so every row collides on the same key and a
/// second insert is rejected. The setup handler still serializes writes with an
/// advisory lock; the index is a backstop, not the primary mechanism.
///
/// `installed_at` is stamped only when the wizard completes; `installed_version`
/// records the Charter version installed so future schema migrations can gate on
/// it.
async fn ensure_setup(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS setup (
            id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            installed_at       date,
            started_at         date,
            installed_by       uuid REFERENCES users(id) ON DELETE SET NULL,
            installed_version  text,
            api_name           text,
            api_description    text,
            created_at         timestamptz NOT NULL DEFAULT now(),
            updated_at         timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS _setup_singleton ON setup ((true))")
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(())
}

async fn drop_setup(pool: &PgPool) -> Result<()> {
    sqlx::query("DROP TABLE IF EXISTS setup CASCADE")
        .execute(pool)
        .await?;
    Ok(())
}
