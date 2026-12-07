use std::collections::{HashMap, HashSet};

use crate::db::{AppendRecord, Entity, Pool, ledger_for_pool, schema_manager};
use chrono::Utc;
use otel::DbOperation;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::registry_config::diff::{self, ImportReport, OutcomeCounts, PruneReport, ReconcileReport};
use crate::registry_config::pool_sql::{DbUuid, pool_execute, pool_query_as, pool_query_as_optional};
use crate::registry_config::telemetry::{exactly_one, len_of, one_if_some, traced};
use crate::registry_config::types::{Config, Field, FieldBinding, Permission, Resource, Webhook};
use crate::registry_config::{Error, Result};

const SELECT_RESOURCE_SQL: &str = r"SELECT id, description, enabled, read_only, allow_anonymous_access
       FROM metadata_resources WHERE name = $1";

const INSERT_RESOURCE_SQL: &str = r"INSERT INTO metadata_resources
         (id, name, description, enabled, read_only, allow_anonymous_access, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7)";

const UPDATE_RESOURCE_SQL: &str = r"UPDATE metadata_resources SET
         description = $2, enabled = $3, read_only = $4,
         allow_anonymous_access = $5, updated_at = $6
       WHERE id = $1";

const SELECT_FIELD_SQL: &str = r"SELECT id, field_type, display_name, description, content_type,
              enum_values, relations
       FROM metadata_fields WHERE name = $1";

const INSERT_FIELD_SQL: &str = r"INSERT INTO metadata_fields
         (id, name, field_type, display_name, description, content_type, enum_values, relations, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)";

const UPDATE_FIELD_SQL: &str = r"UPDATE metadata_fields SET
         field_type = $2, display_name = $3, description = $4, content_type = $5,
         enum_values = $6, relations = $7, updated_at = $8
       WHERE id = $1";

const SELECT_BINDING_SQL: &str = r"SELECT id, required, sortable, searchable, is_unique,
              default_value, validations, generated_from, unique_with
       FROM metadata_resource_fields WHERE resource_id = $1 AND field_id = $2";

const INSERT_BINDING_SQL: &str = r"INSERT INTO metadata_resource_fields
         (id, resource_id, field_id, required, sortable, searchable, is_unique,
          default_value, validations, generated_from, unique_with, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)";

const UPDATE_BINDING_SQL: &str = r"UPDATE metadata_resource_fields SET
         required = $2, sortable = $3, searchable = $4, is_unique = $5,
         default_value = $6, validations = $7, generated_from = $8, unique_with = $9,
         updated_at = $10
       WHERE id = $1";

const SELECT_PERMISSION_SQL: &str = "SELECT id, fields, filters, checks FROM metadata_permissions
       WHERE resource_id = $1 AND role = $2 AND action = $3";

const INSERT_PERMISSION_SQL: &str = r"INSERT INTO metadata_permissions
         (id, resource_id, role, action, fields, filters, checks, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";

const UPDATE_PERMISSION_SQL: &str = r"UPDATE metadata_permissions SET
         fields = $2, filters = $3, checks = $4, updated_at = $5
       WHERE id = $1";

const SELECT_WEBHOOK_SQL: &str = r"SELECT id, url, event_pattern, enabled, headers, retry_config, field_ids
       FROM metadata_webhooks WHERE name = $1";

const INSERT_WEBHOOK_SQL: &str = r"INSERT INTO metadata_webhooks
         (id, name, url, event_pattern, enabled, headers, retry_config, field_ids, updated_at)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)";

const UPDATE_WEBHOOK_SQL: &str = r"UPDATE metadata_webhooks SET
         url = $2, event_pattern = $3, enabled = $4, headers = $5,
         retry_config = $6, field_ids = $7, updated_at = $8
       WHERE id = $1";

const DELETE_RESOURCE_SQL: &str = "DELETE FROM metadata_resources WHERE name = $1";
const DELETE_WEBHOOK_SQL: &str = "DELETE FROM metadata_webhooks WHERE name = $1";
const DELETE_BINDING_SQL: &str = "DELETE FROM metadata_resource_fields
       WHERE resource_id = (SELECT id FROM metadata_resources WHERE name = $1)
         AND field_id = (SELECT id FROM metadata_fields WHERE name = $2)";
const DELETE_PERMISSION_SQL: &str = "DELETE FROM metadata_permissions
       WHERE resource_id = (SELECT id FROM metadata_resources WHERE name = $1)
         AND role = $2
         AND action = $3";
const SELECT_FIELD_ID_SQL: &str = "SELECT id FROM metadata_fields WHERE name = $1";
const FIELD_BINDING_COUNT_SQL: &str = "SELECT count(*) FROM metadata_resource_fields WHERE field_id = $1";
/// Binding count excluding the built-in `auth_users` resource — those rows are
/// not config-managed and must not block reconcile field deletion.
const APP_FIELD_BINDING_COUNT_SQL: &str = "SELECT count(*) FROM metadata_resource_fields rf \
     JOIN metadata_resources r ON r.id = rf.resource_id \
     WHERE rf.field_id = $1 AND r.name <> 'auth_users'";
const DELETE_FIELD_SQL: &str = "DELETE FROM metadata_fields WHERE id = $1";

type ExistingField = (
    DbUuid,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<Value>,
    Option<Value>,
);
type ExistingBinding = (
    DbUuid,
    bool,
    bool,
    bool,
    bool,
    Option<Value>,
    Option<Value>,
    Option<Value>,
    Value,
);
type ExistingPermission = (DbUuid, Value, Option<Value>, Option<Value>);
type ExistingWebhook = (
    DbUuid,
    String,
    String,
    bool,
    Option<Value>,
    Option<Value>,
    Option<Value>,
);

/// Upsert `cfg`, drop rows it does not name, then delete unused field definitions.
///
/// The reference check and webhook range check run first, so a file that
/// cannot be applied leaves the database untouched.
pub(crate) async fn reconcile(pool: &Pool, cfg: &Config, telemetry: &otel::Handle) -> Result<ReconcileReport> {
    // `import` runs the reference + shape checks before any write.
    let import = import(pool, cfg, telemetry).await?;
    let prune = prune(pool, cfg, telemetry).await?;
    let fields_removed = delete_absent_fields(pool, cfg, telemetry).await?;
    Ok(ReconcileReport {
        import,
        prune,
        fields_removed,
    })
}

/// Apply `cfg` to the database. See [`crate::registry_config::Store::import`] for the public
/// entry point and the full contract.
///
/// Upsert order is fields → resources → bindings → permissions → webhooks.
/// Outcomes use a portable read-then-write (no Postgres `xmax`).
pub(crate) async fn import(pool: &Pool, cfg: &Config, telemetry: &otel::Handle) -> Result<ImportReport> {
    crate::registry_config::check_resource_references(cfg)?;
    crate::registry_config::validate_config_shapes(cfg)?;
    // Built-in must exist before relation targets / permissions resolve.
    crate::registry::auth_users::ensure_builtin(pool)
        .await
        .map_err(Error::from)?;

    let mut field_ids: HashMap<String, Uuid> = HashMap::new();
    let mut resource_ids: HashMap<String, Uuid> = HashMap::new();
    let mut changes: Vec<Change> = Vec::new();
    let mut report = ImportReport::default();
    let mut resource_names: HashSet<&str> = cfg.resources.iter().map(|r| r.name.as_str()).collect();
    resource_names.insert(crate::registry::auth_users::RESOURCE_NAME);

    for f in &cfg.fields {
        let (id, outcome) = upsert_field(pool, f, &resource_names, telemetry).await?;
        field_ids.insert(f.name.clone(), id);
        record(&mut report.fields, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("field.{verb}"),
                object: entity("field", id, Some(f.name.clone())),
                data: json!({ "after": f }),
            });
        }
    }

    for r in &cfg.resources {
        let (id, outcome) = upsert_resource(pool, r, telemetry).await?;
        resource_ids.insert(r.name.clone(), id);
        record(&mut report.resources, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("resource.{verb}"),
                object: entity("resource", id, Some(r.name.clone())),
                data: json!({ "after": r }),
            });
        }
    }

    // Built-in is not in the file; resolve its id for permissions that name it.
    if let Some(auth) = crate::db::Resources::new(crate::db::database_for_pool(pool, otel::noop()))
        .find(crate::registry::auth_users::RESOURCE_NAME)
        .await
        .map_err(Error::from)?
    {
        resource_ids.insert(auth.resource.name.clone(), auth.resource.id);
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
            let siblings: Vec<&str> = sibling_names.iter().copied().filter(|name| *name != b.field).collect();
            let target = BindingTarget {
                resource_id,
                field_id,
                resource_name: &r.name,
                siblings: &siblings,
            };
            let (id, outcome) = upsert_binding(pool, &target, b, telemetry).await?;
            record(&mut report.bindings, outcome);
            if let Some(verb) = outcome.verb() {
                changes.push(Change {
                    action: format!("binding.{verb}"),
                    object: entity("binding", id, Some(format!("{}.{}", r.name, b.field))),
                    data: json!({ "after": b }),
                });
            }
        }
    }

    for p in &cfg.permissions {
        let resource_id = *resource_ids
            .get(&p.resource_name)
            .ok_or_else(|| Error::UnknownResource(p.resource_name.clone()))?;
        let known_fields: Vec<&str> = if crate::registry::auth_users::is_auth_users(&p.resource_name) {
            vec![
                crate::registry::auth_users::FIELD_NAME,
                crate::registry::auth_users::FIELD_EMAIL,
            ]
        } else {
            cfg.resources
                .iter()
                .find(|r| r.name == p.resource_name)
                .map(|r| r.fields.iter().map(|b| b.field.as_str()).collect())
                .unwrap_or_default()
        };
        let (id, outcome) = upsert_permission(pool, resource_id, p, &known_fields, telemetry).await?;
        record(&mut report.permissions, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("permission.{verb}"),
                object: entity("permission", id, Some(format!("{} {}", p.role, p.action.as_str()))),
                data: json!({ "after": p }),
            });
        }
    }

    for w in &cfg.webhooks {
        let (id, outcome) = upsert_webhook(pool, w, telemetry).await?;
        record(&mut report.webhooks, outcome);
        if let Some(verb) = outcome.verb() {
            changes.push(Change {
                action: format!("webhook.{verb}"),
                object: entity("webhook", id, Some(w.name.clone())),
                data: json!({ "after": w }),
            });
        }
    }

    record_changes(pool, changes, telemetry).await;

    let manager = schema_manager(pool);
    let field_defs: HashMap<&str, &Field> = cfg.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    for r in &cfg.resources {
        if !r.enabled {
            continue;
        }
        if crate::registry::auth_users::is_auth_users(&r.name) {
            continue;
        }
        manager.ensure_table(&r.name).await?;
        manager.ensure_data_gin_index(&r.name).await?;
        for b in &r.fields {
            let Some(field) = field_defs.get(b.field.as_str()) else {
                continue;
            };
            ensure_binding_data_indexes(manager.as_ref(), &r.name, b, field).await?;
        }
    }

    crate::registry::relation_provision::provision_from_config(pool, cfg, manager.as_ref()).await?;

    Ok(report)
}

const fn record(counts: &mut OutcomeCounts, outcome: Outcome) {
    match outcome {
        Outcome::Created => counts.created += 1,
        Outcome::Updated => counts.updated += 1,
        Outcome::Unchanged => counts.unchanged += 1,
    }
}

#[derive(Clone, Copy)]
enum Outcome {
    Created,
    Updated,
    Unchanged,
}

impl Outcome {
    const fn verb(self) -> Option<&'static str> {
        match self {
            Self::Created => Some("created"),
            Self::Updated => Some("updated"),
            Self::Unchanged => None,
        }
    }
}

struct Change {
    action: String,
    object: Entity,
    data: Value,
}

fn entity(kind: &str, id: Uuid, label: Option<String>) -> Entity {
    Entity {
        kind: kind.to_owned(),
        id: id.to_string(),
        label,
    }
}

async fn record_changes(pool: &Pool, changes: Vec<Change>, telemetry: &otel::Handle) {
    if changes.is_empty() {
        return;
    }
    let ledger = ledger_for_pool(pool, std::sync::Arc::clone(telemetry));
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
                data: Some(change.data),
                context: Some(json!({ "source": "config.import" })),
                ..Default::default()
            })
            .await;
        if let Err(err) = result {
            tracing::warn!(error = %err, "config import: ledger append failed");
        }
    }
}

fn needs_jsonb_key_index(b: &FieldBinding, field: &Field) -> bool {
    if field.ty.as_str() == "relation" {
        return matches!(
            field.relations.as_ref().map(|r| r.ty.as_str()),
            Some("many-to-one" | "one-to-one")
        );
    }
    let unique = b.unique || field.relations.as_ref().is_some_and(|rel| rel.ty == "one-to-one");
    crate::db::needs_data_key_index(b.sortable, unique, field.ty.as_str())
}

/// Ensure jsonb key indexes for one resource binding.
///
/// `uniqueWith` always drops the single-key index first: a prior global UNIQUE
/// btree would otherwise survive beside the new compound index because
/// `CREATE INDEX IF NOT EXISTS` uses a different name.
async fn ensure_binding_data_indexes(
    manager: &dyn crate::db::SchemaManager,
    resource: &str,
    binding: &FieldBinding,
    field: &Field,
) -> Result<()> {
    if !binding.unique_with.is_empty() {
        manager.drop_data_key_index(resource, &binding.field).await?;
        let mut keys: Vec<&str> = Vec::with_capacity(1 + binding.unique_with.len());
        keys.push(binding.field.as_str());
        for sibling in &binding.unique_with {
            keys.push(sibling.as_str());
        }
        manager.ensure_compound_data_key_index(resource, &keys, true).await?;
        if binding.sortable || field.ty.as_str() == "relation" {
            manager.ensure_data_key_index(resource, &binding.field, false).await?;
        }
        return Ok(());
    }
    if needs_jsonb_key_index(binding, field) {
        let unique = binding.unique || field.relations.as_ref().is_some_and(|rel| rel.ty == "one-to-one");
        manager.ensure_data_key_index(resource, &binding.field, unique).await?;
    }
    Ok(())
}

fn json_eq(stored: Option<&Value>, desired: &Value) -> bool {
    match stored {
        None | Some(Value::Null) => desired.is_null(),
        Some(v) => v == desired,
    }
}

async fn upsert_resource(pool: &Pool, r: &Resource, telemetry: &otel::Handle) -> Result<(Uuid, Outcome)> {
    crate::registry::Resources::validate_shape(&kernel::types::CreateResourceInput::from(r))
        .map_err(|e| Error::validation("resource", r.name.clone(), e))?;

    #[expect(clippy::type_complexity)]
    let existing: Option<(DbUuid, Option<String>, bool, bool, bool)> = traced(
        telemetry,
        DbOperation::Select,
        "resources",
        SELECT_RESOURCE_SQL,
        one_if_some,
        async {
            let row = pool_query_as_optional!(pool, SELECT_RESOURCE_SQL, &r.name).await?;
            Ok(row)
        },
    )
    .await?;

    let now = Utc::now();
    match existing {
        None => {
            let id = Uuid::new_v4();
            traced(
                telemetry,
                DbOperation::Insert,
                "resources",
                INSERT_RESOURCE_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        INSERT_RESOURCE_SQL,
                        id,
                        &r.name,
                        &r.description,
                        r.enabled,
                        r.read_only,
                        r.allow_anonymous_access,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Created))
        }
        Some((id, description, enabled, read_only, allow_anonymous_access)) => {
            let id = Uuid::from(id);
            let unchanged = description == r.description
                && enabled == r.enabled
                && read_only == r.read_only
                && allow_anonymous_access == r.allow_anonymous_access;
            if unchanged {
                return Ok((id, Outcome::Unchanged));
            }
            traced(
                telemetry,
                DbOperation::Update,
                "resources",
                UPDATE_RESOURCE_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        UPDATE_RESOURCE_SQL,
                        id,
                        &r.description,
                        r.enabled,
                        r.read_only,
                        r.allow_anonymous_access,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Updated))
        }
    }
}

async fn upsert_field(
    pool: &Pool,
    f: &Field,
    resource_names: &HashSet<&str>,
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    crate::registry::Fields::validate_shape(&crate::registry_config::convert::field_input(f))
        .map_err(|e| Error::validation("field", f.name.clone(), e))?;
    if let Some(rel) = &f.relations
        && !resource_names.contains(rel.resource.as_str())
    {
        return Err(Error::validation(
            "field",
            f.name.clone(),
            kernel::validation::ValidationErrors {
                errors: vec![kernel::validation::FieldError {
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

    let existing: Option<ExistingField> = traced(
        telemetry,
        DbOperation::Select,
        "fields",
        SELECT_FIELD_SQL,
        one_if_some,
        async {
            let row = pool_query_as_optional!(pool, SELECT_FIELD_SQL, &f.name).await?;
            Ok(row)
        },
    )
    .await?;

    let now = Utc::now();
    match existing {
        None => {
            let id = Uuid::new_v4();
            traced(
                telemetry,
                DbOperation::Insert,
                "fields",
                INSERT_FIELD_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        INSERT_FIELD_SQL,
                        id,
                        &f.name,
                        f.ty.as_str(),
                        &f.display_name,
                        &f.description,
                        &f.content_type,
                        &enum_values,
                        &relations,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Created))
        }
        Some((id, field_type, display_name, description, content_type, db_enum, db_relations)) => {
            let id = Uuid::from(id);
            let unchanged = field_type == f.ty.as_str()
                && display_name == f.display_name
                && description == f.description
                && content_type == f.content_type
                && json_eq(db_enum.as_ref(), &enum_values)
                && json_eq(db_relations.as_ref(), &relations);
            if unchanged {
                return Ok((id, Outcome::Unchanged));
            }
            traced(
                telemetry,
                DbOperation::Update,
                "fields",
                UPDATE_FIELD_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        UPDATE_FIELD_SQL,
                        id,
                        f.ty.as_str(),
                        &f.display_name,
                        &f.description,
                        &f.content_type,
                        &enum_values,
                        &relations,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Updated))
        }
    }
}

struct BindingTarget<'a> {
    resource_id: Uuid,
    field_id: Uuid,
    resource_name: &'a str,
    siblings: &'a [&'a str],
}

async fn upsert_binding(
    pool: &Pool,
    target: &BindingTarget<'_>,
    b: &FieldBinding,
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    crate::registry::ResourceFields::validate_shape(
        &crate::registry_config::convert::binding_input(b),
        target.siblings,
    )
    .map_err(|e| Error::validation("binding", format!("{}.{}", target.resource_name, b.field), e))?;

    let validations = if b.validations.is_empty() {
        Value::Null
    } else {
        Value::Array(b.validations.clone())
    };
    let generated_from = b
        .generated_from
        .as_ref()
        .map_or(Value::Null, crate::registry_config::convert::generated_from_value);
    let unique_with = Value::Array(b.unique_with.iter().map(|s| Value::String(s.clone())).collect());

    let existing: Option<ExistingBinding> = traced(
        telemetry,
        DbOperation::Select,
        "resource_fields",
        SELECT_BINDING_SQL,
        one_if_some,
        async {
            let row = pool_query_as_optional!(pool, SELECT_BINDING_SQL, target.resource_id, target.field_id).await?;
            Ok(row)
        },
    )
    .await?;

    let now = Utc::now();
    match existing {
        None => {
            let id = Uuid::new_v4();
            traced(
                telemetry,
                DbOperation::Insert,
                "resource_fields",
                INSERT_BINDING_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        INSERT_BINDING_SQL,
                        id,
                        target.resource_id,
                        target.field_id,
                        b.required,
                        b.sortable,
                        b.searchable,
                        b.unique,
                        &b.default_value,
                        &validations,
                        &generated_from,
                        &unique_with,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Created))
        }
        Some((
            id,
            required,
            sortable,
            searchable,
            is_unique,
            default_value,
            db_validations,
            db_generated,
            db_unique_with,
        )) => {
            let id = Uuid::from(id);
            let unchanged = required == b.required
                && sortable == b.sortable
                && searchable == b.searchable
                && is_unique == b.unique
                && json_eq(default_value.as_ref(), &b.default_value)
                && json_eq(db_validations.as_ref(), &validations)
                && json_eq(db_generated.as_ref(), &generated_from)
                && json_eq(Some(&db_unique_with), &unique_with);
            if unchanged {
                return Ok((id, Outcome::Unchanged));
            }
            traced(
                telemetry,
                DbOperation::Update,
                "resource_fields",
                UPDATE_BINDING_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        UPDATE_BINDING_SQL,
                        id,
                        b.required,
                        b.sortable,
                        b.searchable,
                        b.unique,
                        &b.default_value,
                        &validations,
                        &generated_from,
                        &unique_with,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Updated))
        }
    }
}

async fn upsert_permission(
    pool: &Pool,
    resource_id: Uuid,
    p: &Permission,
    known_fields: &[&str],
    telemetry: &otel::Handle,
) -> Result<(Uuid, Outcome)> {
    crate::registry::Permissions::validate_shape_with_fields(
        &crate::registry_config::convert::permission_input(p, resource_id),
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

    let existing: Option<ExistingPermission> = traced(
        telemetry,
        DbOperation::Select,
        "permissions",
        SELECT_PERMISSION_SQL,
        one_if_some,
        async {
            let row =
                pool_query_as_optional!(pool, SELECT_PERMISSION_SQL, resource_id, &p.role, p.action.as_str()).await?;
            Ok(row)
        },
    )
    .await?;

    let now = Utc::now();
    match existing {
        None => {
            let id = Uuid::new_v4();
            traced(
                telemetry,
                DbOperation::Insert,
                "permissions",
                INSERT_PERMISSION_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        INSERT_PERMISSION_SQL,
                        id,
                        resource_id,
                        &p.role,
                        p.action.as_str(),
                        &fields,
                        &filters,
                        &checks,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Created))
        }
        Some((id, db_fields, db_filters, db_checks)) => {
            let id = Uuid::from(id);
            let unchanged =
                db_fields == fields && json_eq(db_filters.as_ref(), &filters) && json_eq(db_checks.as_ref(), &checks);
            if unchanged {
                return Ok((id, Outcome::Unchanged));
            }
            traced(
                telemetry,
                DbOperation::Update,
                "permissions",
                UPDATE_PERMISSION_SQL,
                exactly_one,
                async {
                    pool_execute!(pool, UPDATE_PERMISSION_SQL, id, &fields, &filters, &checks, now).await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Updated))
        }
    }
}

async fn upsert_webhook(pool: &Pool, w: &Webhook, telemetry: &otel::Handle) -> Result<(Uuid, Outcome)> {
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

    let existing: Option<ExistingWebhook> = traced(
        telemetry,
        DbOperation::Select,
        "webhooks",
        SELECT_WEBHOOK_SQL,
        one_if_some,
        async {
            let row = pool_query_as_optional!(pool, SELECT_WEBHOOK_SQL, &w.name).await?;
            Ok(row)
        },
    )
    .await?;

    let now = Utc::now();
    match existing {
        None => {
            let id = Uuid::new_v4();
            traced(
                telemetry,
                DbOperation::Insert,
                "webhooks",
                INSERT_WEBHOOK_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        INSERT_WEBHOOK_SQL,
                        id,
                        &w.name,
                        &w.url,
                        &w.event_pattern,
                        w.enabled,
                        &headers,
                        &retry_config,
                        &field_ids,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Created))
        }
        Some((id, url, event_pattern, enabled, db_headers, db_retry, db_fields)) => {
            let id = Uuid::from(id);
            let unchanged = url == w.url
                && event_pattern == w.event_pattern
                && enabled == w.enabled
                && json_eq(db_headers.as_ref(), &headers)
                && json_eq(db_retry.as_ref(), &retry_config)
                && json_eq(db_fields.as_ref(), &field_ids);
            if unchanged {
                return Ok((id, Outcome::Unchanged));
            }
            traced(
                telemetry,
                DbOperation::Update,
                "webhooks",
                UPDATE_WEBHOOK_SQL,
                exactly_one,
                async {
                    pool_execute!(
                        pool,
                        UPDATE_WEBHOOK_SQL,
                        id,
                        &w.url,
                        &w.event_pattern,
                        w.enabled,
                        &headers,
                        &retry_config,
                        &field_ids,
                        now
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;
            Ok((id, Outcome::Updated))
        }
    }
}

pub(crate) async fn delete_resource(pool: &Pool, name: &str, telemetry: &otel::Handle) -> Result<bool> {
    let removed = traced(
        telemetry,
        DbOperation::Delete,
        "resources",
        DELETE_RESOURCE_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let n = pool_execute!(pool, DELETE_RESOURCE_SQL, name).await?;
            Ok(n > 0)
        },
    )
    .await?;

    if removed {
        schema_manager(pool).drop_table(name).await?;
    }
    Ok(removed)
}

pub(crate) async fn delete_webhook(pool: &Pool, name: &str, telemetry: &otel::Handle) -> Result<bool> {
    traced(
        telemetry,
        DbOperation::Delete,
        "webhooks",
        DELETE_WEBHOOK_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let n = pool_execute!(pool, DELETE_WEBHOOK_SQL, name).await?;
            Ok(n > 0)
        },
    )
    .await
}

pub(crate) async fn prune(pool: &Pool, cfg: &Config, telemetry: &otel::Handle) -> Result<PruneReport> {
    cfg.validate_webhooks()?;
    let live = crate::registry_config::export::export(pool, telemetry).await?;
    let plan = diff::diff(cfg, &live);
    let orphan_resources: HashSet<&str> = plan
        .resources
        .iter()
        .filter(|e| e.change == diff::Change::WouldRemain)
        .map(|e| e.name.as_str())
        .collect();

    let mut report = PruneReport::default();
    let mut changes = Vec::new();
    let manager = schema_manager(pool);

    for binding in plan.bindings.iter().filter(|e| e.change == diff::Change::WouldRemain) {
        report.bindings += 1;
        if orphan_resources.contains(binding.resource_name.as_str()) {
            continue;
        }
        // Keep built-in auth_users bindings across prune.
        if crate::registry::auth_users::is_auth_users(&binding.resource_name) {
            continue;
        }
        if delete_binding(pool, &binding.resource_name, &binding.field, telemetry).await? {
            changes.push(deleted_binding(binding));
        }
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
        if crate::registry::auth_users::is_auth_users(&permission.resource_name) {
            continue;
        }
        if delete_permission(
            pool,
            &permission.resource_name,
            &permission.role,
            &permission.action,
            telemetry,
        )
        .await?
        {
            changes.push(deleted_permission(permission));
        }
    }

    for resource in plan.resources.iter().filter(|e| e.change == diff::Change::WouldRemain) {
        if crate::registry::auth_users::is_auth_users(&resource.name) {
            continue;
        }
        let removed = delete_resource(pool, &resource.name, telemetry).await?;
        report.resources += 1;
        if removed {
            changes.push(Change {
                action: "resource.deleted".to_owned(),
                object: Entity {
                    kind: "resource".to_owned(),
                    id: resource.name.clone(),
                    label: Some(resource.name.clone()),
                },
                data: json!({ "before": { "name": resource.name } }),
            });
            for binding in plan
                .bindings
                .iter()
                .filter(|binding| binding.change == diff::Change::WouldRemain && binding.resource_name == resource.name)
            {
                changes.push(deleted_binding(binding));
            }
            for permission in plan.permissions.iter().filter(|permission| {
                permission.change == diff::Change::WouldRemain && permission.resource_name == resource.name
            }) {
                changes.push(deleted_permission(permission));
            }
        }
    }

    for webhook in plan.webhooks.iter().filter(|e| e.change == diff::Change::WouldRemain) {
        let removed = delete_webhook(pool, &webhook.name, telemetry).await?;
        report.webhooks += 1;
        if removed {
            changes.push(Change {
                action: "webhook.deleted".to_owned(),
                object: Entity {
                    kind: "webhook".to_owned(),
                    id: webhook.name.clone(),
                    label: Some(webhook.name.clone()),
                },
                data: json!({ "before": { "name": webhook.name } }),
            });
        }
    }

    record_changes(pool, changes, telemetry).await;

    Ok(report)
}

fn deleted_binding(binding: &diff::BindingEntry) -> Change {
    let label = binding.label();
    Change {
        action: "binding.deleted".to_owned(),
        object: Entity {
            kind: "binding".to_owned(),
            id: label.clone(),
            label: Some(label),
        },
        data: json!({
            "before": {
                "resource": binding.resource_name,
                "field": binding.field,
            }
        }),
    }
}

fn deleted_permission(permission: &diff::PermissionEntry) -> Change {
    let label = permission.label();
    Change {
        action: "permission.deleted".to_owned(),
        object: Entity {
            kind: "permission".to_owned(),
            id: label.clone(),
            label: Some(label),
        },
        data: json!({
            "before": {
                "resource": permission.resource_name,
                "role": permission.role,
                "action": permission.action,
            }
        }),
    }
}

/// Delete field definitions the file no longer names, after bindings are gone.
///
/// Checks every candidate's binding count before deleting any of them, and
/// refuses the whole step when one is still attached.
async fn delete_absent_fields(pool: &Pool, cfg: &Config, telemetry: &otel::Handle) -> Result<usize> {
    let live = crate::registry_config::export::export(pool, telemetry).await?;
    let plan = diff::diff(cfg, &live);
    let mut doomed = Vec::new();
    for field in plan
        .fields
        .iter()
        .filter(|entry| entry.change == diff::Change::WouldRemain)
    {
        let existing: Option<(DbUuid,)> = traced(
            telemetry,
            DbOperation::Select,
            "fields",
            SELECT_FIELD_ID_SQL,
            one_if_some,
            async {
                let row = pool_query_as_optional!(pool, SELECT_FIELD_ID_SQL, &field.name).await?;
                Ok(row)
            },
        )
        .await?;
        let Some((id,)) = existing else {
            continue;
        };
        let id = Uuid::from(id);
        let counts: Vec<(i64,)> = traced(
            telemetry,
            DbOperation::Select,
            "resource_fields",
            APP_FIELD_BINDING_COUNT_SQL,
            len_of,
            async {
                let rows = pool_query_as!(pool, APP_FIELD_BINDING_COUNT_SQL, id).await?;
                Ok(rows)
            },
        )
        .await?;
        let count = counts.first().map_or(0, |row| row.0);
        if count > 0 {
            return Err(Error::FieldStillBound {
                name: field.name.clone(),
                count: u64::try_from(count).unwrap_or(u64::MAX),
            });
        }
        // Still bound only to auth_users (or unbound): leave the catalog row
        // when auth_users holds it; otherwise it is safe to delete.
        let total: Vec<(i64,)> = traced(
            telemetry,
            DbOperation::Select,
            "resource_fields",
            FIELD_BINDING_COUNT_SQL,
            len_of,
            async {
                let rows = pool_query_as!(pool, FIELD_BINDING_COUNT_SQL, id).await?;
                Ok(rows)
            },
        )
        .await?;
        if total.first().map_or(0, |row| row.0) > 0 {
            continue;
        }
        doomed.push((id, field.name.clone()));
    }

    let mut changes = Vec::new();
    for (id, name) in &doomed {
        let removed = traced(
            telemetry,
            DbOperation::Delete,
            "fields",
            DELETE_FIELD_SQL,
            |removed: &bool| u64::from(*removed),
            async {
                let n = pool_execute!(pool, DELETE_FIELD_SQL, id).await?;
                Ok(n > 0)
            },
        )
        .await?;
        if removed {
            changes.push(Change {
                action: "field.deleted".to_owned(),
                object: entity("field", *id, Some(name.clone())),
                data: json!({ "before": { "name": name } }),
            });
        }
    }
    let removed = changes.len();
    record_changes(pool, changes, telemetry).await;
    Ok(removed)
}

async fn delete_binding(pool: &Pool, resource_name: &str, field_name: &str, telemetry: &otel::Handle) -> Result<bool> {
    traced(
        telemetry,
        DbOperation::Delete,
        "resource_fields",
        DELETE_BINDING_SQL,
        |removed: &bool| u64::from(*removed),
        async {
            let n = pool_execute!(pool, DELETE_BINDING_SQL, resource_name, field_name).await?;
            Ok(n > 0)
        },
    )
    .await
}

async fn delete_permission(
    pool: &Pool,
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
            let n = pool_execute!(pool, DELETE_PERMISSION_SQL, resource_name, role, action).await?;
            Ok(n > 0)
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::{Field, FieldBinding, ensure_binding_data_indexes};
    use crate::db::{Result as DbResult, SchemaManager};
    use async_trait::async_trait;
    use kernel::types::FieldType;
    use serde_json::Value;
    use std::sync::Mutex;

    #[derive(Default)]
    struct RecordingSchemaManager {
        calls: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl SchemaManager for RecordingSchemaManager {
        async fn ensure_table(&self, _name: &str) -> DbResult<String> {
            Ok(String::new())
        }
        async fn drop_table(&self, _name: &str) -> DbResult<()> {
            Ok(())
        }
        async fn table_exists(&self, _name: &str) -> DbResult<bool> {
            Ok(true)
        }
        async fn table_is_current(&self, _name: &str) -> DbResult<bool> {
            Ok(true)
        }
        async fn ensure_index(&self, _table: &str, _columns: &[&str], _unique: bool) -> DbResult<String> {
            Ok(String::new())
        }
        async fn ensure_data_gin_index(&self, _table: &str) -> DbResult<String> {
            Ok(String::new())
        }
        async fn ensure_data_key_index(&self, table: &str, key: &str, unique: bool) -> DbResult<String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("ensure_data_key_index:{table}:{key}:unique={unique}"));
            Ok(String::new())
        }
        async fn drop_data_key_index(&self, table: &str, key: &str) -> DbResult<()> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("drop_data_key_index:{table}:{key}"));
            Ok(())
        }
        async fn ensure_compound_data_key_index(&self, table: &str, keys: &[&str], unique: bool) -> DbResult<String> {
            self.calls.lock().unwrap().push(format!(
                "ensure_compound_data_key_index:{table}:{}:unique={unique}",
                keys.join("+")
            ));
            Ok(String::new())
        }
        async fn ensure_data_path_index(&self, _table: &str, _path: &[&str], _unique: bool) -> DbResult<String> {
            Ok(String::new())
        }
        async fn ensure_junction_table(&self, _name: &str) -> DbResult<String> {
            Ok(String::new())
        }
        async fn ensure_junction_pair_unique(
            &self,
            _table: &str,
            _left_key: &str,
            _right_key: &str,
        ) -> DbResult<String> {
            Ok(String::new())
        }
        fn data_key_index_name(&self, table: &str, key: &str) -> String {
            format!("idx_{table}_data_{key}")
        }
    }

    fn text_field(name: &str) -> Field {
        Field {
            name: name.to_owned(),
            ty: FieldType::Text,
            display_name: None,
            description: None,
            content_type: None,
            enum_values: Vec::new(),
            relations: None,
        }
    }

    fn binding(field: &str, unique_with: &[&str]) -> FieldBinding {
        FieldBinding {
            field: field.to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            unique: true,
            unique_with: unique_with.iter().map(|s| (*s).to_owned()).collect(),
            default_value: Value::Null,
            validations: Vec::new(),
            generated_from: None,
        }
    }

    #[tokio::test]
    async fn unique_with_drops_single_key_index_before_compound() {
        let manager = RecordingSchemaManager::default();
        let field = text_field("name");
        let binding = binding("name", &["user_id"]);
        ensure_binding_data_indexes(&manager, "tags", &binding, &field)
            .await
            .expect("index plan");
        let calls = manager.calls.lock().unwrap().clone();
        assert_eq!(
            calls,
            vec![
                "drop_data_key_index:tags:name".to_owned(),
                "ensure_compound_data_key_index:tags:name+user_id:unique=true".to_owned(),
            ],
            "re-importing uniqueWith must drop the old global UNIQUE btree first"
        );
    }

    #[tokio::test]
    async fn unique_with_sortable_recreates_nonunique_btree_after_drop() {
        let manager = RecordingSchemaManager::default();
        let field = text_field("name");
        let mut binding = binding("name", &["user_id"]);
        binding.sortable = true;
        ensure_binding_data_indexes(&manager, "tags", &binding, &field)
            .await
            .expect("index plan");
        let calls = manager.calls.lock().unwrap().clone();
        assert_eq!(
            calls,
            vec![
                "drop_data_key_index:tags:name".to_owned(),
                "ensure_compound_data_key_index:tags:name+user_id:unique=true".to_owned(),
                "ensure_data_key_index:tags:name:unique=false".to_owned(),
            ]
        );
    }

    #[tokio::test]
    async fn plain_unique_keeps_single_key_index() {
        let manager = RecordingSchemaManager::default();
        let field = text_field("slug");
        let binding = binding("slug", &[]);
        ensure_binding_data_indexes(&manager, "posts", &binding, &field)
            .await
            .expect("index plan");
        let calls = manager.calls.lock().unwrap().clone();
        assert_eq!(calls, vec!["ensure_data_key_index:posts:slug:unique=true".to_owned()]);
    }
}
