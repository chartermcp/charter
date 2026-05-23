use sqlx::PgPool;

use crate::Result;

/// Create the four registry tables (`sn_resources`, `sn_fields`,
/// `sn_permissions`, `sn_webhooks`) and their indexes if they don't already
/// exist. Safe to call repeatedly.
///
/// Schema layout:
///   - `sn_resources` is the parent; `sn_fields` and `sn_permissions` carry
///     `resource_id` foreign keys with `ON DELETE CASCADE`.
///   - `sn_webhooks` is standalone (events are matched by name/glob).
///   - Indexes target the dominant access pattern: resource → fields and
///     resource → permissions, plus a (resource_id, role, action) covering
///     index for permission checks.
pub async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS sn_resources (
            id                     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name                   text NOT NULL UNIQUE,
            description            text,
            enabled                boolean NOT NULL DEFAULT true,
            read_only              boolean NOT NULL DEFAULT false,
            allow_anonymous_access boolean NOT NULL DEFAULT false,
            created_at             timestamptz NOT NULL DEFAULT now(),
            updated_at             timestamptz NOT NULL DEFAULT now()
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query("ALTER TABLE sn_resources DROP COLUMN IF EXISTS enable_soft_delete")
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS sn_fields (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id     uuid NOT NULL REFERENCES sn_resources(id) ON DELETE CASCADE,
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
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS sn_permissions (
            id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            resource_id  uuid NOT NULL REFERENCES sn_resources(id) ON DELETE CASCADE,
            role         text NOT NULL,
            action       text NOT NULL,
            fields       jsonb NOT NULL DEFAULT '[]'::jsonb,
            filters      jsonb,
            checks       jsonb,
            created_at   timestamptz NOT NULL DEFAULT now(),
            updated_at   timestamptz NOT NULL DEFAULT now(),
            UNIQUE (resource_id, role, action)
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS sn_webhooks (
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
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    for sql in [
        "CREATE INDEX IF NOT EXISTS idx_sn_fields_resource_id ON sn_fields (resource_id)",
        "CREATE INDEX IF NOT EXISTS idx_sn_permissions_resource_id ON sn_permissions (resource_id)",
        "CREATE INDEX IF NOT EXISTS idx_sn_permissions_role ON sn_permissions (role)",
        "CREATE INDEX IF NOT EXISTS idx_sn_permissions_lookup ON sn_permissions (resource_id, role, action)",
        "CREATE INDEX IF NOT EXISTS idx_sn_webhooks_enabled ON sn_webhooks (enabled)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Drop every registry table (in dependency order). Used by tests and
/// `nido config reset`. Cascades remove any FK-dependent rows.
pub async fn drop_schema(pool: &PgPool) -> Result<()> {
    for sql in [
        "DROP TABLE IF EXISTS sn_permissions CASCADE",
        "DROP TABLE IF EXISTS sn_fields CASCADE",
        "DROP TABLE IF EXISTS sn_webhooks CASCADE",
        "DROP TABLE IF EXISTS sn_resources CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
