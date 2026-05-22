use std::collections::HashMap;

use db::Manager;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::types::{Config, Field, FieldType, Permission, Resource, Webhook};
use crate::{Error, Result};

/// Apply `cfg` to the database. Upserts registry rows in `sn_*` tables and
/// (for each enabled resource) creates the matching data table via
/// `db::Manager`. Idempotent — re-running with the same config is a no-op
/// beyond `updated_at` bumps.
///
/// Pruning is intentionally not done here: rows present in the database but
/// absent from `cfg` are left alone. Use `delete_resource` / `delete_webhook`
/// to remove things explicitly.
pub async fn import(pool: &PgPool, cfg: &Config) -> Result<()> {
    let mut tx = pool.begin().await?;

    let mut resource_ids: HashMap<String, Uuid> = HashMap::new();
    for r in &cfg.resources {
        let id = upsert_resource(&mut tx, r).await?;
        resource_ids.insert(r.name.clone(), id);
    }

    for f in &cfg.fields {
        let resource_id = *resource_ids
            .get(&f.resource_name)
            .ok_or_else(|| Error::UnknownResource(f.resource_name.clone()))?;
        upsert_field(&mut tx, resource_id, f).await?;
    }

    for p in &cfg.permissions {
        let resource_id = *resource_ids
            .get(&p.resource_name)
            .ok_or_else(|| Error::UnknownResource(p.resource_name.clone()))?;
        upsert_permission(&mut tx, resource_id, p).await?;
    }

    for w in &cfg.webhooks {
        upsert_webhook(&mut tx, w).await?;
    }

    tx.commit().await?;

    // Data tables (separate from the registry commit so a partial failure
    // here doesn't roll back metadata that was correctly stored).
    let manager = Manager::new(pool.clone());
    for r in &cfg.resources {
        if !r.enabled {
            continue;
        }
        manager.ensure_table(&r.name).await?;
        manager.ensure_data_gin_index(&r.name).await?;

        for f in cfg.fields.iter().filter(|f| f.resource_name == r.name) {
            if needs_jsonb_key_index(f) {
                manager.ensure_data_key_index(&r.name, &f.name, f.unique).await?;
            }
        }
    }

    Ok(())
}

fn needs_jsonb_key_index(f: &Field) -> bool {
    f.unique || f.sortable || matches!(f.ty, FieldType::Relation)
}

async fn upsert_resource(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    r: &Resource,
) -> Result<Uuid> {
    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO sn_resources
             (name, description, enabled, read_only, enable_soft_delete, allow_anonymous_access, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, now())
           ON CONFLICT (name) DO UPDATE SET
             description            = EXCLUDED.description,
             enabled                = EXCLUDED.enabled,
             read_only              = EXCLUDED.read_only,
             enable_soft_delete     = EXCLUDED.enable_soft_delete,
             allow_anonymous_access = EXCLUDED.allow_anonymous_access,
             updated_at             = now()
           RETURNING id"#,
    )
    .bind(&r.name)
    .bind(&r.description)
    .bind(r.enabled)
    .bind(r.read_only)
    .bind(r.enable_soft_delete)
    .bind(r.allow_anonymous_access)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

async fn upsert_field(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    resource_id: Uuid,
    f: &Field,
) -> Result<Uuid> {
    let enum_values = if f.enum_values.is_empty() {
        Value::Null
    } else {
        serde_json::to_value(&f.enum_values)?
    };
    let validations = if f.validations.is_empty() {
        Value::Null
    } else {
        Value::Array(f.validations.clone())
    };
    let generated_from = match &f.generated_from {
        Some(g) => serde_json::to_value(g)?,
        None => Value::Null,
    };
    let relations = match &f.relations {
        Some(r) => serde_json::to_value(r)?,
        None => Value::Null,
    };

    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO sn_fields
             (resource_id, name, field_type, required, sortable, searchable, is_unique,
              display_name, description, content_type, default_value, enum_values,
              validations, generated_from, relations, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, now())
           ON CONFLICT (resource_id, name) DO UPDATE SET
             field_type     = EXCLUDED.field_type,
             required       = EXCLUDED.required,
             sortable       = EXCLUDED.sortable,
             searchable     = EXCLUDED.searchable,
             is_unique      = EXCLUDED.is_unique,
             display_name   = EXCLUDED.display_name,
             description    = EXCLUDED.description,
             content_type   = EXCLUDED.content_type,
             default_value  = EXCLUDED.default_value,
             enum_values    = EXCLUDED.enum_values,
             validations    = EXCLUDED.validations,
             generated_from = EXCLUDED.generated_from,
             relations      = EXCLUDED.relations,
             updated_at     = now()
           RETURNING id"#,
    )
    .bind(resource_id)
    .bind(&f.name)
    .bind(f.ty.as_str())
    .bind(f.required)
    .bind(f.sortable)
    .bind(f.searchable)
    .bind(f.unique)
    .bind(&f.display_name)
    .bind(&f.description)
    .bind(&f.content_type)
    .bind(&f.default_value)
    .bind(&enum_values)
    .bind(&validations)
    .bind(&generated_from)
    .bind(&relations)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

async fn upsert_permission(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    resource_id: Uuid,
    p: &Permission,
) -> Result<Uuid> {
    let fields = serde_json::to_value(&p.fields)?;
    let filters = if p.filters.is_empty() {
        Value::Null
    } else {
        Value::Array(p.filters.clone())
    };
    let checks = if p.checks.is_empty() {
        Value::Null
    } else {
        Value::Array(p.checks.clone())
    };

    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO sn_permissions
             (resource_id, role, action, fields, filters, checks, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, now())
           ON CONFLICT (resource_id, role, action) DO UPDATE SET
             fields     = EXCLUDED.fields,
             filters    = EXCLUDED.filters,
             checks     = EXCLUDED.checks,
             updated_at = now()
           RETURNING id"#,
    )
    .bind(resource_id)
    .bind(&p.role)
    .bind(p.action.as_str())
    .bind(&fields)
    .bind(&filters)
    .bind(&checks)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

async fn upsert_webhook(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w: &Webhook,
) -> Result<Uuid> {
    let headers = match &w.headers {
        Some(h) => serde_json::to_value(h)?,
        None => Value::Null,
    };
    let retry_config = match &w.retry_config {
        Some(r) => serde_json::to_value(r)?,
        None => Value::Null,
    };
    let field_ids = match &w.field_ids {
        Some(ids) => serde_json::to_value(ids)?,
        None => Value::Null,
    };

    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO sn_webhooks
             (name, url, event_pattern, enabled, headers, retry_config, field_ids, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, now())
           ON CONFLICT (name) DO UPDATE SET
             url           = EXCLUDED.url,
             event_pattern = EXCLUDED.event_pattern,
             enabled       = EXCLUDED.enabled,
             headers       = EXCLUDED.headers,
             retry_config  = EXCLUDED.retry_config,
             field_ids     = EXCLUDED.field_ids,
             updated_at    = now()
           RETURNING id"#,
    )
    .bind(&w.name)
    .bind(&w.url)
    .bind(&w.event_pattern)
    .bind(w.enabled)
    .bind(&headers)
    .bind(&retry_config)
    .bind(&field_ids)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

/// Remove a resource (cascades to its fields and permissions) and drop the
/// underlying data table.
pub async fn delete_resource(pool: &PgPool, name: &str) -> Result<bool> {
    let result = sqlx::query("DELETE FROM sn_resources WHERE name = $1")
        .bind(name)
        .execute(pool)
        .await?;
    let removed = result.rows_affected() > 0;
    if removed {
        Manager::new(pool.clone()).drop_table(name).await?;
    }
    Ok(removed)
}

/// Remove a webhook by name.
pub async fn delete_webhook(pool: &PgPool, name: &str) -> Result<bool> {
    let result = sqlx::query("DELETE FROM sn_webhooks WHERE name = $1")
        .bind(name)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
