use sqlx::PgPool;

use crate::Result;
use crate::auth::schema as auth_schema;
use crate::queue::schema as queue_schema;

/// Create every snaapi-managed table (registry + auth) and its indexes if
/// they don't already exist. Safe to call repeatedly — the runtime entry
/// point invoked by `snaapi serve` and `snaapi import`.
///
/// Layout:
///   - Registry tables (`resources`, `fields`, `permissions`, `webhooks`)
///     describe the user-defined resources. `resources` is the parent;
///     `fields` and `permissions` carry `resource_id` foreign keys with
///     `ON DELETE CASCADE`. `webhooks` is standalone.
///   - Auth tables (`user`, `session`, `account`, …) match Better Auth's
///     defaults column-for-column.
pub async fn ensure_schema(pool: &PgPool) -> Result<()> {
    ensure_registry(pool).await?;
    auth_schema::ensure_schema(pool).await?;
    queue_schema::ensure_schema(pool).await?;
    Ok(())
}

/// Drop every snaapi-managed table (registry + auth + queue). Used by tests
/// and `snaapi config reset`. Cascades remove FK-dependent rows.
pub async fn drop_schema(pool: &PgPool) -> Result<()> {
    queue_schema::drop_schema(pool).await?;
    auth_schema::drop_schema(pool).await?;
    drop_registry(pool).await?;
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
    .execute(&mut *tx)
    .await?;

    for sql in [
        "CREATE INDEX IF NOT EXISTS idx_fields_resource_id ON fields (resource_id)",
        "CREATE INDEX IF NOT EXISTS idx_permissions_resource_id ON permissions (resource_id)",
        "CREATE INDEX IF NOT EXISTS idx_permissions_role ON permissions (role)",
        "CREATE INDEX IF NOT EXISTS idx_permissions_lookup ON permissions (resource_id, role, action)",
        "CREATE INDEX IF NOT EXISTS idx_webhooks_enabled ON webhooks (enabled)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

async fn drop_registry(pool: &PgPool) -> Result<()> {
    for sql in [
        "DROP TABLE IF EXISTS permissions CASCADE",
        "DROP TABLE IF EXISTS fields CASCADE",
        "DROP TABLE IF EXISTS webhooks CASCADE",
        "DROP TABLE IF EXISTS resources CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
