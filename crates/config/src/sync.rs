use std::collections::{HashMap, HashSet};

use db::{AppendRecord, Entity, Ledger, Manager, PostgresLedger};
use otel::DbOperation;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::diff::{self, ImportReport, OutcomeCounts, PruneReport};
use crate::telemetry::{exactly_one, one_if_some, traced};
use crate::types::{Config, Field, FieldBinding, Permission, Resource, Webhook};
use crate::{Error, Result};

const RESOURCE_ID_SQL: &str = "SELECT id FROM metadata_resources WHERE name = $1";

const UPSERT_RESOURCE_SQL: &str = r"INSERT INTO metadata_resources
         (name, description, enabled, read_only, allow_anonymous_access, updated_at)
       VALUES ($1, $2, $3, $4, $5, now())
       ON CONFLICT (name) DO UPDATE SET
         description            = EXCLUDED.description,
         enabled                = EXCLUDED.enabled,
         read_only              = EXCLUDED.read_only,
         allow_anonymous_access = EXCLUDED.allow_anonymous_access,
         updated_at             = now()
       WHERE metadata_resources.description            IS DISTINCT FROM EXCLUDED.description
          OR metadata_resources.enabled                IS DISTINCT FROM EXCLUDED.enabled
          OR metadata_resources.read_only              IS DISTINCT FROM EXCLUDED.read_only
          OR metadata_resources.allow_anonymous_access IS DISTINCT FROM EXCLUDED.allow_anonymous_access
       RETURNING id, (xmax::text::bigint = 0)";

const FIELD_ID_SQL: &str = "SELECT id FROM metadata_fields WHERE name = $1";

const UPSERT_FIELD_SQL: &str = r"INSERT INTO metadata_fields
         (name, field_type, display_name, description, content_type, enum_values, relations, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7, now())
       ON CONFLICT (name) DO UPDATE SET
         field_type     = EXCLUDED.field_type,
         display_name   = EXCLUDED.display_name,
         description    = EXCLUDED.description,
         content_type   = EXCLUDED.content_type,
         enum_values    = EXCLUDED.enum_values,
         relations      = EXCLUDED.relations,
         updated_at     = now()
       WHERE metadata_fields.field_type   IS DISTINCT FROM EXCLUDED.field_type
          OR metadata_fields.display_name IS DISTINCT FROM EXCLUDED.display_name
          OR metadata_fields.description  IS DISTINCT FROM EXCLUDED.description
          OR metadata_fields.content_type IS DISTINCT FROM EXCLUDED.content_type
          OR metadata_fields.enum_values  IS DISTINCT FROM EXCLUDED.enum_values
          OR metadata_fields.relations    IS DISTINCT FROM EXCLUDED.relations
       RETURNING id, (xmax::text::bigint = 0)";

const RESOURCE_FIELD_ID_SQL: &str =
    "SELECT id FROM metadata_resource_fields WHERE resource_id = $1 AND field_id = $2";

const UPSERT_RESOURCE_FIELD_SQL: &str = r"INSERT INTO metadata_resource_fields
         (resource_id, field_id, required, sortable, searchable, is_unique,
          default_value, validations, generated_from, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now())
       ON CONFLICT (resource_id, field_id) DO UPDATE SET
         required       = EXCLUDED.required,
         sortable       = EXCLUDED.sortable,
         searchable     = EXCLUDED.searchable,
         is_unique      = EXCLUDED.is_unique,
         default_value  = EXCLUDED.default_value,
         validations    = EXCLUDED.validations,
         generated_from = EXCLUDED.generated_from,
         updated_at     = now()
       WHERE metadata_resource_fields.required       IS DISTINCT FROM EXCLUDED.required
          OR metadata_resource_fields.sortable       IS DISTINCT FROM EXCLUDED.sortable
          OR metadata_resource_fields.searchable     IS DISTINCT FROM EXCLUDED.searchable
          OR metadata_resource_fields.is_unique      IS DISTINCT FROM EXCLUDED.is_unique
          OR metadata_resource_fields.default_value  IS DISTINCT FROM EXCLUDED.default_value
          OR metadata_resource_fields.validations    IS DISTINCT FROM EXCLUDED.validations
          OR metadata_resource_fields.generated_from IS DISTINCT FROM EXCLUDED.generated_from
       RETURNING id, (xmax::text::bigint = 0)";

const PERMISSION_ID_SQL: &str =
    "SELECT id FROM metadata_permissions WHERE resource_id = $1 AND role = $2 AND action = $3";

const UPSERT_PERMISSION_SQL: &str = r"INSERT INTO metadata_permissions
         (resource_id, role, action, fields, filters, checks, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, now())
       ON CONFLICT (resource_id, role, action) DO UPDATE SET
         fields     = EXCLUDED.fields,
         filters    = EXCLUDED.filters,
         checks     = EXCLUDED.checks,
         updated_at = now()
       WHERE metadata_permissions.fields  IS DISTINCT FROM EXCLUDED.fields
          OR metadata_permissions.filters IS DISTINCT FROM EXCLUDED.filters
          OR metadata_permissions.checks  IS DISTINCT FROM EXCLUDED.checks
       RETURNING id, (xmax::text::bigint = 0)";

const WEBHOOK_ID_SQL: &str = "SELECT id FROM metadata_webhooks WHERE name = $1";

const UPSERT_WEBHOOK_SQL: &str = r"INSERT INTO metadata_webhooks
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
       WHERE metadata_webhooks.url           IS DISTINCT FROM EXCLUDED.url
          OR metadata_webhooks.event_pattern IS DISTINCT FROM EXCLUDED.event_pattern
          OR metadata_webhooks.enabled       IS DISTINCT FROM EXCLUDED.enabled
          OR metadata_webhooks.headers       IS DISTINCT FROM EXCLUDED.headers
          OR metadata_webhooks.retry_config  IS DISTINCT FROM EXCLUDED.retry_config
          OR metadata_webhooks.field_ids     IS DISTINCT FROM EXCLUDED.field_ids
       RETURNING id, (xmax::text::bigint = 0)";

const DELETE_RESOURCE_SQL: &str = "DELETE FROM metadata_resources WHERE name = $1";

const DELETE_WEBHOOK_SQL: &str = "DELETE FROM metadata_webhooks WHERE name = $1";

const DELETE_BINDING_SQL: &str = "DELETE FROM metadata_resource_fields
       WHERE resource_id = (SELECT id FROM metadata_resources WHERE name = $1)
         AND field_id = (SELECT id FROM metadata_fields WHERE name = $2)";

const DELETE_PERMISSION_SQL: &str = "DELETE FROM metadata_permissions
       WHERE resource_id = (SELECT id FROM metadata_resources WHERE name = $1)
         AND role = $2
         AND action = $3";

/// Apply `cfg` to the database. See [`crate::Store::import`] for the public
/// entry point and the full contract.
///
/// Upsert order is fields (definitions) → resources → bindings →
/// permissions → webhooks: bindings need both a `field_id` and a
/// `resource_id` resolved first.
pub(crate) async fn import(
    pool: &PgPool,
    cfg: &Config,
    telemetry: &otel::Handle,
) -> Result<ImportReport> {
    let mut tx = pool.begin().await?;

    let mut field_ids: HashMap<String, Uuid> = HashMap::new();
    let mut resource_ids: HashMap<String, Uuid> = HashMap::new();
    let mut changes: Vec<Change> = Vec::new();
    let mut report = ImportReport::default();

    let resource_names: HashSet<&str> = cfg.resources.iter().map(|r| r.name.as_str()).collect();

    for f in &cfg.fields {
        let (id, outcome) = upsert_field(&mut tx, f, &resource_names, telemetry).await?;
        field_ids.insert(f.name.clone(), id);
        record(&mut report.fields, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("field.{verb}"),
                object: entity("field", id, Some(f.name.clone())),
                after: serde_json::to_value(f)?,
            });
        }
    }

    for r in &cfg.resources {
        let (id, outcome) = upsert_resource(&mut tx, r, telemetry).await?;
        resource_ids.insert(r.name.clone(), id);
        record(&mut report.resources, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("resource.{verb}"),
                object: entity("resource", id, Some(r.name.clone())),
                after: serde_json::to_value(r)?,
            });
        }
    }

    for r in &cfg.resources {
        let resource_id = *resource_ids
            .get(&r.name)
            .ok_or_else(|| Error::UnknownResource(r.name.clone()))?;
        let sibling_names: Vec<&str> = r.fields.iter().map(|b| b.field.as_str()).collect();

        for b in &r.fields {
            let field_id = *field_ids
                .get(&b.field)
                .ok_or_else(|| Error::UnknownField(b.field.clone()))?;
            let siblings: Vec<&str> = sibling_names
                .iter()
                .copied()
                .filter(|name| *name != b.field)
                .collect();
            let target = BindingTarget {
                resource_id,
                field_id,
                resource_name: &r.name,
                siblings: &siblings,
            };

            let (id, outcome) = upsert_binding(&mut tx, &target, b, telemetry).await?;
            record(&mut report.bindings, outcome);
            if let Some(verb) = outcome.verb() {
                changes.push(Change {
                    action: format!("binding.{verb}"),
                    object: entity("binding", id, Some(format!("{}.{}", r.name, b.field))),
                    after: serde_json::to_value(b)?,
                });
            }
        }
    }

    for p in &cfg.permissions {
        let resource_id = *resource_ids
            .get(&p.resource_name)
            .ok_or_else(|| Error::UnknownResource(p.resource_name.clone()))?;
        let known_fields: Vec<&str> = cfg
            .resources
            .iter()
            .find(|r| r.name == p.resource_name)
            .map(|r| r.fields.iter().map(|b| b.field.as_str()).collect())
            .unwrap_or_default();
        let (id, outcome) =
            upsert_permission(&mut tx, resource_id, p, &known_fields, telemetry).await?;
        record(&mut report.permissions, outcome);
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
        let (id, outcome) = upsert_webhook(&mut tx, w, telemetry).await?;
        record(&mut report.webhooks, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("webhook.{verb}"),
                object: entity("webhook", id, Some(w.name.clone())),
                after: serde_json::to_value(w)?,
            });
        }
    }

    tx.commit().await?;

    record_changes(pool, changes, telemetry).await;

    // Data tables are created separately so a partial failure here doesn't
    // roll back metadata that was correctly stored.
    let manager = Manager::new(pool.clone());
    let field_defs: HashMap<&str, &Field> =
        cfg.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    for r in &cfg.resources {
        if !r.enabled {
            continue;
        }
        manager.ensure_table(&r.name).await?;
        manager.ensure_data_gin_index(&r.name).await?;

        for b in &r.fields {
            // Already validated to exist during the binding upsert pass above.
            let Some(field) = field_defs.get(b.field.as_str()) else {
                continue;
            };
            if needs_jsonb_key_index(b, field) {
                manager
                    .ensure_data_key_index(&r.name, &b.field, b.unique)
                    .await?;
            }
        }
    }

    Ok(report)
}

const fn record(counts: &mut OutcomeCounts, outcome: Outcome) {
    match outcome {
        Outcome::Created => counts.created += 1,
        Outcome::Updated => counts.updated += 1,
        Outcome::Unchanged => counts.unchanged += 1,
    }
}

/// Outcome of an upsert, derived from the `DO UPDATE ... WHERE` guard and
/// `RETURNING ... (xmax::text::bigint = 0)`.
#[derive(Clone, Copy)]
enum Outcome {
    Created,
    Updated,
    Unchanged,
}

impl Outcome {
    /// `inserted` is `xmax = 0`: true for a fresh insert, false for an update.
    const fn from_insert(inserted: bool) -> Self {
        if inserted {
            Self::Created
        } else {
            Self::Updated
        }
    }

    /// The ledger action verb for this outcome, or `None` for a no-op.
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
/// Best-effort: the registry rows are already committed, so a ledger failure
/// is logged and swallowed rather than failing the import.
async fn record_changes(pool: &PgPool, changes: Vec<Change>, telemetry: &otel::Handle) {
    if changes.is_empty() {
        return;
    }
    let ledger = PostgresLedger::new(pool.clone()).with_telemetry(std::sync::Arc::clone(telemetry));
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

const fn needs_jsonb_key_index(b: &FieldBinding, field: &Field) -> bool {
    db::needs_data_key_index(b.sortable, b.unique, field.ty.as_str())
}

async fn upsert_resource(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    r: &Resource,
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    // Validate before writing anything, so a malformed name/description fails
    // the whole import atomically (the transaction rolls back on drop when
    // `import`'s `?` bails before `tx.commit()`).
    registry::Resources::validate_shape(&types::CreateResourceInput::from(r))
        .map_err(|e| Error::validation("resource", r.name.clone(), e))?;

    // `WHERE` gates the `DO UPDATE` on a real difference, so an unchanged
    // re-import writes no row. `(xmax = 0)` is true for a fresh insert.
    let upserted: Option<(Uuid, bool)> = traced(
        telemetry,
        DbOperation::Insert,
        "resources",
        UPSERT_RESOURCE_SQL,
        one_if_some,
        async {
            let row = sqlx::query_as(UPSERT_RESOURCE_SQL)
                .bind(&r.name)
                .bind(&r.description)
                .bind(r.enabled)
                .bind(r.read_only)
                .bind(r.allow_anonymous_access)
                .fetch_optional(&mut **tx)
                .await?;
            Ok(row)
        },
    )
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        // Matched exactly — fetch its id for FK resolution.
        let id: Uuid = traced(
            telemetry,
            DbOperation::Select,
            "resources",
            RESOURCE_ID_SQL,
            exactly_one,
            async {
                let id = sqlx::query_scalar(RESOURCE_ID_SQL)
                    .bind(&r.name)
                    .fetch_one(&mut **tx)
                    .await?;
                Ok(id)
            },
        )
        .await?;
        Ok((id, Outcome::Unchanged))
    }
}

async fn upsert_field(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    f: &Field,
    resource_names: &HashSet<&str>,
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    // Same reasoning as `upsert_resource`. `Fields::validate_shape` skips the
    // `type` one_of check (redundant since `f.ty` is already a closed enum)
    // but still runs the `enum_values`/`relations` shape checks.
    registry::Fields::validate_shape(&crate::convert::field_input(f))
        .map_err(|e| Error::validation("field", f.name.clone(), e))?;
    if let Some(rel) = &f.relations
        && !resource_names.contains(rel.resource.as_str())
    {
        return Err(Error::validation(
            "field",
            f.name.clone(),
            validation::ValidationErrors {
                errors: vec![validation::FieldError {
                    field: "relations.resource".to_owned(),
                    code: "not_found",
                    message: format!("resource `{}` is not declared in this file", rel.resource),
                }],
            },
        ));
    }

    let enum_values = if f.enum_values.is_empty() {
        Value::Null
    } else {
        serde_json::to_value(&f.enum_values)?
    };
    let relations = match &f.relations {
        Some(r) => serde_json::to_value(r)?,
        None => Value::Null,
    };

    let upserted: Option<(Uuid, bool)> = traced(
        telemetry,
        DbOperation::Insert,
        "fields",
        UPSERT_FIELD_SQL,
        one_if_some,
        async {
            let row = sqlx::query_as(UPSERT_FIELD_SQL)
                .bind(&f.name)
                .bind(f.ty.as_str())
                .bind(&f.display_name)
                .bind(&f.description)
                .bind(&f.content_type)
                .bind(&enum_values)
                .bind(&relations)
                .fetch_optional(&mut **tx)
                .await?;
            Ok(row)
        },
    )
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid = traced(
            telemetry,
            DbOperation::Select,
            "fields",
            FIELD_ID_SQL,
            exactly_one,
            async {
                let id = sqlx::query_scalar(FIELD_ID_SQL)
                    .bind(&f.name)
                    .fetch_one(&mut **tx)
                    .await?;
                Ok(id)
            },
        )
        .await?;
        Ok((id, Outcome::Unchanged))
    }
}

/// The resolved identity of one `resources[].fields[]` entry, bundled so
/// `upsert_binding` stays under the argument-count lint.
struct BindingTarget<'a> {
    resource_id: Uuid,
    field_id: Uuid,
    resource_name: &'a str,
    siblings: &'a [&'a str],
}

async fn upsert_binding(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    target: &BindingTarget<'_>,
    b: &FieldBinding,
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    // Same reasoning as `upsert_resource`/`upsert_field`.
    registry::ResourceFields::validate_shape(&crate::convert::binding_input(b), target.siblings)
        .map_err(|e| {
            Error::validation(
                "binding",
                format!("{}.{}", target.resource_name, b.field),
                e,
            )
        })?;

    let validations = if b.validations.is_empty() {
        Value::Null
    } else {
        Value::Array(b.validations.clone())
    };
    let generated_from = b
        .generated_from
        .as_ref()
        .map_or(Value::Null, crate::convert::generated_from_value);

    let upserted: Option<(Uuid, bool)> = traced(
        telemetry,
        DbOperation::Insert,
        "resource_fields",
        UPSERT_RESOURCE_FIELD_SQL,
        one_if_some,
        async {
            let row = sqlx::query_as(UPSERT_RESOURCE_FIELD_SQL)
                .bind(target.resource_id)
                .bind(target.field_id)
                .bind(b.required)
                .bind(b.sortable)
                .bind(b.searchable)
                .bind(b.unique)
                .bind(&b.default_value)
                .bind(&validations)
                .bind(&generated_from)
                .fetch_optional(&mut **tx)
                .await?;
            Ok(row)
        },
    )
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid = traced(
            telemetry,
            DbOperation::Select,
            "resource_fields",
            RESOURCE_FIELD_ID_SQL,
            exactly_one,
            async {
                let id = sqlx::query_scalar(RESOURCE_FIELD_ID_SQL)
                    .bind(target.resource_id)
                    .bind(target.field_id)
                    .fetch_one(&mut **tx)
                    .await?;
                Ok(id)
            },
        )
        .await?;
        Ok((id, Outcome::Unchanged))
    }
}

async fn upsert_permission(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    resource_id: Uuid,
    p: &Permission,
    known_fields: &[&str],
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    // Same reasoning as `upsert_resource`/`upsert_field`. `Permissions::
    // validate_shape` skips the `action` one_of check against the HTTP
    // 4-verb allow-list — config's `Action` enum has a fifth variant,
    // `import`, that HTTP/MCP don't accept but config does.
    registry::Permissions::validate_shape_with_fields(
        &crate::convert::permission_input(p, resource_id),
        known_fields,
    )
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

    let upserted: Option<(Uuid, bool)> = traced(
        telemetry,
        DbOperation::Insert,
        "permissions",
        UPSERT_PERMISSION_SQL,
        one_if_some,
        async {
            let row = sqlx::query_as(UPSERT_PERMISSION_SQL)
                .bind(resource_id)
                .bind(&p.role)
                .bind(p.action.as_str())
                .bind(&fields)
                .bind(&filters)
                .bind(&checks)
                .fetch_optional(&mut **tx)
                .await?;
            Ok(row)
        },
    )
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid = traced(
            telemetry,
            DbOperation::Select,
            "permissions",
            PERMISSION_ID_SQL,
            exactly_one,
            async {
                let id = sqlx::query_scalar(PERMISSION_ID_SQL)
                    .bind(resource_id)
                    .bind(&p.role)
                    .bind(p.action.as_str())
                    .fetch_one(&mut **tx)
                    .await?;
                Ok(id)
            },
        )
        .await?;
        Ok((id, Outcome::Unchanged))
    }
}

async fn upsert_webhook(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    w: &Webhook,
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    // Same place as the resource/field/permission shape checks, so a webhook
    // policy the delivery job would ignore rolls the whole import back.
    w.validate_retry_config()?;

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

    let upserted: Option<(Uuid, bool)> = traced(
        telemetry,
        DbOperation::Insert,
        "webhooks",
        UPSERT_WEBHOOK_SQL,
        one_if_some,
        async {
            let row = sqlx::query_as(UPSERT_WEBHOOK_SQL)
                .bind(&w.name)
                .bind(&w.url)
                .bind(&w.event_pattern)
                .bind(w.enabled)
                .bind(&headers)
                .bind(&retry_config)
                .bind(&field_ids)
                .fetch_optional(&mut **tx)
                .await?;
            Ok(row)
        },
    )
    .await?;

    if let Some((id, inserted)) = upserted {
        Ok((id, Outcome::from_insert(inserted)))
    } else {
        let id: Uuid = traced(
            telemetry,
            DbOperation::Select,
            "webhooks",
            WEBHOOK_ID_SQL,
            exactly_one,
            async {
                let id = sqlx::query_scalar(WEBHOOK_ID_SQL)
                    .bind(&w.name)
                    .fetch_one(&mut **tx)
                    .await?;
                Ok(id)
            },
        )
        .await?;
        Ok((id, Outcome::Unchanged))
    }
}

/// Remove a resource (cascades to its bindings and permissions) and drop the
/// underlying data table. See [`crate::Store::delete_resource`].
pub(crate) async fn delete_resource(
    pool: &PgPool,
    name: &str,
    telemetry: &otel::Handle,
) -> Result<bool> {
    let removed = traced(
        telemetry,
        DbOperation::Delete,
        "resources",
        DELETE_RESOURCE_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let result = sqlx::query(DELETE_RESOURCE_SQL)
                .bind(name)
                .execute(pool)
                .await?;
            Ok(result.rows_affected() > 0)
        },
    )
    .await?;

    if removed {
        Manager::new(pool.clone()).drop_table(name).await?;
    }
    Ok(removed)
}

/// Remove a webhook by name. See [`crate::Store::delete_webhook`].
pub(crate) async fn delete_webhook(
    pool: &PgPool,
    name: &str,
    telemetry: &otel::Handle,
) -> Result<bool> {
    traced(
        telemetry,
        DbOperation::Delete,
        "webhooks",
        DELETE_WEBHOOK_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let result = sqlx::query(DELETE_WEBHOOK_SQL)
                .bind(name)
                .execute(pool)
                .await?;
            Ok(result.rows_affected() > 0)
        },
    )
    .await
}

/// Delete registry rows present in the database but missing from `cfg`.
/// Bindings are pruned; field *definitions* never are — remove those via
/// `charter fields delete` once nothing binds them. See
/// [`crate::Store::prune`].
pub(crate) async fn prune(
    pool: &PgPool,
    cfg: &Config,
    telemetry: &otel::Handle,
) -> Result<PruneReport> {
    // Prune deletes on the strength of what the file says, so a file we would
    // refuse to import must not decide what gets removed either.
    cfg.validate_webhooks()?;

    let live = crate::export::export(pool, telemetry).await?;
    let plan = diff::diff(cfg, &live);

    let orphan_resources: HashSet<&str> = plan
        .resources
        .iter()
        .filter(|e| e.change == diff::Change::WouldRemain)
        .map(|e| e.name.as_str())
        .collect();

    let mut report = PruneReport::default();
    let manager = Manager::new(pool.clone());

    for binding in plan
        .bindings
        .iter()
        .filter(|e| e.change == diff::Change::WouldRemain)
    {
        report.bindings += 1;
        if orphan_resources.contains(binding.resource_name.as_str()) {
            continue;
        }
        delete_binding(pool, &binding.resource_name, &binding.field, telemetry).await?;
        manager
            .drop_data_key_index(&binding.resource_name, &binding.field)
            .await?;
    }

    for permission in plan
        .permissions
        .iter()
        .filter(|e| e.change == diff::Change::WouldRemain)
    {
        report.permissions += 1;
        if orphan_resources.contains(permission.resource_name.as_str()) {
            continue;
        }
        delete_permission(
            pool,
            &permission.resource_name,
            &permission.role,
            &permission.action,
            telemetry,
        )
        .await?;
    }

    for resource in plan
        .resources
        .iter()
        .filter(|e| e.change == diff::Change::WouldRemain)
    {
        delete_resource(pool, &resource.name, telemetry).await?;
        report.resources += 1;
    }

    for webhook in plan
        .webhooks
        .iter()
        .filter(|e| e.change == diff::Change::WouldRemain)
    {
        delete_webhook(pool, &webhook.name, telemetry).await?;
        report.webhooks += 1;
    }

    Ok(report)
}

async fn delete_binding(
    pool: &PgPool,
    resource_name: &str,
    field_name: &str,
    telemetry: &otel::Handle,
) -> Result<bool> {
    traced(
        telemetry,
        DbOperation::Delete,
        "resource_fields",
        DELETE_BINDING_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let result = sqlx::query(DELETE_BINDING_SQL)
                .bind(resource_name)
                .bind(field_name)
                .execute(pool)
                .await?;
            Ok(result.rows_affected() > 0)
        },
    )
    .await
}

async fn delete_permission(
    pool: &PgPool,
    resource_name: &str,
    role: &str,
    action: &str,
    telemetry: &otel::Handle,
) -> Result<bool> {
    traced(
        telemetry,
        DbOperation::Delete,
        "permissions",
        DELETE_PERMISSION_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let result = sqlx::query(DELETE_PERMISSION_SQL)
                .bind(resource_name)
                .bind(role)
                .bind(action)
                .execute(pool)
                .await?;
            Ok(result.rows_affected() > 0)
        },
    )
    .await
}
