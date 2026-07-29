use std::collections::HashMap;

use db::{AppendRecord, Entity, Ledger, Manager, PostgresLedger};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::types::{Config, Field, FieldType, Permission, Resource, Webhook};
use crate::{Error, Result};

/// Apply `cfg` to the database.
///
/// Upserts registry rows in the registry tables and (for each enabled resource)
/// creates the matching data table via `db::Manager`. Idempotent — each upsert's
/// `DO UPDATE` is gated on a real difference, so re-running with an unchanged
/// config touches no rows (no `updated_at` bump) and writes no ledger entries.
///
/// Every actual create/update is recorded in the audit ledger (best-effort,
/// after the registry commit), attributed to a synthetic `config-import` actor.
///
/// Pruning is intentionally not done here: rows present in the database but
/// absent from `cfg` are left alone. Use `delete_resource` / `delete_webhook`
/// to remove things explicitly.
pub async fn import(pool: &PgPool, cfg: &Config) -> Result<()> {
    let mut tx = pool.begin().await?;

    let mut resource_ids: HashMap<String, Uuid> = HashMap::new();
    let mut changes: Vec<Change> = Vec::new();

    for r in &cfg.resources {
        let (id, outcome) = upsert_resource(&mut tx, r).await?;
        resource_ids.insert(r.name.clone(), id);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("resource.{verb}"),
                object: entity("resource", id, Some(r.name.clone())),
                after: serde_json::to_value(r)?,
            });
        }
    }

    for f in &cfg.fields {
        let resource_id = *resource_ids
            .get(&f.resource_name)
            .ok_or_else(|| Error::UnknownResource(f.resource_name.clone()))?;
        let (id, outcome) = upsert_field(&mut tx, resource_id, f).await?;
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("field.{verb}"),
                object: entity("field", id, Some(f.name.clone())),
                after: serde_json::to_value(f)?,
            });
        }
    }

    for p in &cfg.permissions {
        let resource_id = *resource_ids
            .get(&p.resource_name)
            .ok_or_else(|| Error::UnknownResource(p.resource_name.clone()))?;
        let (id, outcome) = upsert_permission(&mut tx, resource_id, p).await?;
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("permission.{verb}"),
                object: entity(
                    "permission",
                    id,
                    Some(format!("{} {}", p.role, p.action.as_str())),
                ),
                after: serde_json::to_value(p)?,
            });
        }
    }

    for w in &cfg.webhooks {
        let (id, outcome) = upsert_webhook(&mut tx, w).await?;
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("webhook.{verb}"),
                object: entity("webhook", id, Some(w.name.clone())),
                after: serde_json::to_value(w)?,
            });
        }
    }

    tx.commit().await?;

    // Registry rows are committed; record what actually changed in the ledger.
    record_changes(pool, changes).await;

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
                manager
                    .ensure_data_key_index(&r.name, &f.name, f.unique)
                    .await?;
            }
        }
    }

    Ok(())
}

/// Whether an upsert inserted a new row, updated an existing one, or matched an
/// existing row that needed no change. Derived from each upsert's conditional
/// `DO UPDATE ... WHERE` + `RETURNING ... (xmax::text::bigint = 0)`.
#[derive(Clone, Copy)]
enum Outcome {
    Created,
    Updated,
    Unchanged,
}

impl Outcome {
    /// Classify an upsert that returned a row: `inserted` (from `xmax = 0`) is
    /// true for a fresh insert, false for an actual update. The no-row case
    /// (an existing row that matched exactly) is [`Outcome::Unchanged`],
    /// determined by the caller.
    const fn from_insert(inserted: bool) -> Self {
        if inserted {
            Self::Created
        } else {
            Self::Updated
        }
    }

    /// The ledger action verb for this outcome, or `None` for a no-op (which is
    /// not recorded — re-importing an unchanged config writes no ledger rows).
    const fn verb(self) -> Option<&'static str> {
        match self {
            Self::Created => Some("created"),
            Self::Updated => Some("updated"),
            Self::Unchanged => None,
        }
    }
}

/// One audited registry change captured during [`import`].
struct Change {
    action: String,
    object: Entity,
    after: Value,
}

/// The affected-row [`Entity`] for an audit record.
fn entity(kind: &str, id: Uuid, label: Option<String>) -> Entity {
    Entity {
        kind: kind.to_owned(),
        id: id.to_string(),
        label,
    }
}

/// Append the captured registry changes to the audit ledger, attributed to a
/// synthetic `system`/`config-import` actor.
///
/// Best-effort: the registry rows are already committed, so a ledger failure is
/// logged and swallowed rather than failing the import. Uses the pool (the
/// import transaction is already committed).
async fn record_changes(pool: &PgPool, changes: Vec<Change>) {
    if changes.is_empty() {
        return;
    }
    let ledger = PostgresLedger::new(pool.clone());
    let subject = Entity {
        kind: "system".to_owned(),
        id: "config-import".to_owned(),
        label: None,
    };
    for change in changes {
        let result = ledger
            .append(AppendRecord {
                action: change.action,
                subject: Some(subject.clone()),
                object: Some(change.object),
                data: Some(json!({ "after": change.after })),
                context: Some(json!({ "source": "config.import" })),
                ..Default::default()
            })
            .await;
        if let Err(err) = result {
            tracing::warn!(error = %err, "config import: ledger append failed");
        }
    }
}

const fn needs_jsonb_key_index(f: &Field) -> bool {
    f.unique || f.sortable || matches!(f.ty, FieldType::Relation)
}

async fn upsert_resource(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    r: &Resource,
) -> Result<(Uuid, Outcome)> {
    // Validate before writing anything, so a malformed name/description
    // fails the whole import atomically (the transaction is rolled back on
    // drop when `import`'s `?` bails without reaching `tx.commit()`) rather
    // than after some earlier rows are already upserted. `validate_shape` is
    // the DB-free entry point `registry::Resources` exposes specifically for
    // this (see `crates/registry/src/resources.rs`) — it applies the same
    // `identifier`/length rules the HTTP metadata API enforces, without
    // needing a `Database` handle or duplicating `create`'s name-conflict
    // pre-flight (this upsert already handles "does this name exist").
    registry::Resources::validate_shape(&types::CreateResourceInput::from(r))
        .map_err(|e| Error::validation("resource", r.name.clone(), e))?;

    // The `WHERE` gates the `DO UPDATE` on a real difference, so an unchanged
    // re-import neither bumps `updated_at` nor returns a row. `(xmax = 0)`
    // (cast via text to dodge the `xid`/int operator ambiguity) is true for a
    // fresh insert, false for an update.
    let upserted: Option<(Uuid, bool)> = sqlx::query_as(
        r"INSERT INTO resources
             (name, description, enabled, read_only, allow_anonymous_access, updated_at)
           VALUES ($1, $2, $3, $4, $5, now())
           ON CONFLICT (name) DO UPDATE SET
             description            = EXCLUDED.description,
             enabled                = EXCLUDED.enabled,
             read_only              = EXCLUDED.read_only,
             allow_anonymous_access = EXCLUDED.allow_anonymous_access,
             updated_at             = now()
           WHERE resources.description            IS DISTINCT FROM EXCLUDED.description
              OR resources.enabled                IS DISTINCT FROM EXCLUDED.enabled
              OR resources.read_only              IS DISTINCT FROM EXCLUDED.read_only
              OR resources.allow_anonymous_access IS DISTINCT FROM EXCLUDED.allow_anonymous_access
           RETURNING id, (xmax::text::bigint = 0)",
    )
    .bind(&r.name)
    .bind(&r.description)
    .bind(r.enabled)
    .bind(r.read_only)
    .bind(r.allow_anonymous_access)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        // Existing row matched exactly — fetch its id for FK resolution.
        let id: Uuid = sqlx::query_scalar("SELECT id FROM resources WHERE name = $1")
            .bind(&r.name)
            .fetch_one(&mut **tx)
            .await?;
        Ok((id, Outcome::Unchanged))
    }
}

async fn upsert_field(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    resource_id: Uuid,
    f: &Field,
) -> Result<(Uuid, Outcome)> {
    // Same reasoning as `upsert_resource`: validate before the upsert SQL
    // runs, inside the still-open transaction, so a bad field fails the
    // import atomically. `Fields::validate_shape` skips the `type` one_of
    // check `Fields::create` applies for the HTTP/MCP paths — redundant here
    // since `f.ty` is already a closed `FieldType` enum the parser enforced
    // (see `crates/registry/src/fields.rs` and `crate::convert`'s module
    // doc) — but still runs the `enum_values`/`relations` shape checks via
    // `registry::rules::check_field_shape`.
    registry::Fields::validate_shape(&crate::convert::field_input(f, resource_id))
        .map_err(|e| Error::validation("field", format!("{}.{}", f.resource_name, f.name), e))?;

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

    let upserted: Option<(Uuid, bool)> = sqlx::query_as(
        r"INSERT INTO fields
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
           WHERE fields.field_type     IS DISTINCT FROM EXCLUDED.field_type
              OR fields.required       IS DISTINCT FROM EXCLUDED.required
              OR fields.sortable       IS DISTINCT FROM EXCLUDED.sortable
              OR fields.searchable     IS DISTINCT FROM EXCLUDED.searchable
              OR fields.is_unique      IS DISTINCT FROM EXCLUDED.is_unique
              OR fields.display_name   IS DISTINCT FROM EXCLUDED.display_name
              OR fields.description    IS DISTINCT FROM EXCLUDED.description
              OR fields.content_type   IS DISTINCT FROM EXCLUDED.content_type
              OR fields.default_value  IS DISTINCT FROM EXCLUDED.default_value
              OR fields.enum_values    IS DISTINCT FROM EXCLUDED.enum_values
              OR fields.validations    IS DISTINCT FROM EXCLUDED.validations
              OR fields.generated_from IS DISTINCT FROM EXCLUDED.generated_from
              OR fields.relations      IS DISTINCT FROM EXCLUDED.relations
           RETURNING id, (xmax::text::bigint = 0)",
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
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid =
            sqlx::query_scalar("SELECT id FROM fields WHERE resource_id = $1 AND name = $2")
                .bind(resource_id)
                .bind(&f.name)
                .fetch_one(&mut **tx)
                .await?;
        Ok((id, Outcome::Unchanged))
    }
}

async fn upsert_permission(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    resource_id: Uuid,
    p: &Permission,
) -> Result<(Uuid, Outcome)> {
    // Same reasoning as `upsert_resource`/`upsert_field`. `Permissions::
    // validate_shape` skips the `action` one_of check against
    // `registry::rules::HTTP_ACTIONS` (the four CRUD verbs) — config's
    // `Action` enum has a fifth variant, `import`, that HTTP/MCP don't
    // accept but config does (see `examples/homes.yaml`'s `role: agent,
    // action: import` entry, and the doc on `HTTP_ACTIONS` in
    // `crates/registry/src/rules.rs`).
    registry::Permissions::validate_shape(&crate::convert::permission_input(p, resource_id))
        .map_err(|e| {
            Error::validation(
                "permission",
                format!("{} {} {}", p.resource_name, p.role, p.action.as_str()),
                e,
            )
        })?;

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

    let upserted: Option<(Uuid, bool)> = sqlx::query_as(
        r"INSERT INTO permissions
             (resource_id, role, action, fields, filters, checks, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, now())
           ON CONFLICT (resource_id, role, action) DO UPDATE SET
             fields     = EXCLUDED.fields,
             filters    = EXCLUDED.filters,
             checks     = EXCLUDED.checks,
             updated_at = now()
           WHERE permissions.fields  IS DISTINCT FROM EXCLUDED.fields
              OR permissions.filters IS DISTINCT FROM EXCLUDED.filters
              OR permissions.checks  IS DISTINCT FROM EXCLUDED.checks
           RETURNING id, (xmax::text::bigint = 0)",
    )
    .bind(resource_id)
    .bind(&p.role)
    .bind(p.action.as_str())
    .bind(&fields)
    .bind(&filters)
    .bind(&checks)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid = sqlx::query_scalar(
            "SELECT id FROM permissions WHERE resource_id = $1 AND role = $2 AND action = $3",
        )
        .bind(resource_id)
        .bind(&p.role)
        .bind(p.action.as_str())
        .fetch_one(&mut **tx)
        .await?;
        Ok((id, Outcome::Unchanged))
    }
}

async fn upsert_webhook(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w: &Webhook,
) -> Result<(Uuid, Outcome)> {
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

    let upserted: Option<(Uuid, bool)> = sqlx::query_as(
        r"INSERT INTO webhooks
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
           WHERE webhooks.url           IS DISTINCT FROM EXCLUDED.url
              OR webhooks.event_pattern IS DISTINCT FROM EXCLUDED.event_pattern
              OR webhooks.enabled       IS DISTINCT FROM EXCLUDED.enabled
              OR webhooks.headers       IS DISTINCT FROM EXCLUDED.headers
              OR webhooks.retry_config  IS DISTINCT FROM EXCLUDED.retry_config
              OR webhooks.field_ids     IS DISTINCT FROM EXCLUDED.field_ids
           RETURNING id, (xmax::text::bigint = 0)",
    )
    .bind(&w.name)
    .bind(&w.url)
    .bind(&w.event_pattern)
    .bind(w.enabled)
    .bind(&headers)
    .bind(&retry_config)
    .bind(&field_ids)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM webhooks WHERE name = $1")
            .bind(&w.name)
            .fetch_one(&mut **tx)
            .await?;
        Ok((id, Outcome::Unchanged))
    }
}

/// Remove a resource (cascades to its fields and permissions) and drop the
/// underlying data table.
pub async fn delete_resource(pool: &PgPool, name: &str) -> Result<bool> {
    let result = sqlx::query("DELETE FROM resources WHERE name = $1")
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
    let result = sqlx::query("DELETE FROM webhooks WHERE name = $1")
        .bind(name)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
