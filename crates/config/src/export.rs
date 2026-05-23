use std::collections::HashMap;

use indexmap::IndexMap;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::types::{
    Action, Config, Field, FieldType, GeneratedFrom, Permission, Relation, Resource, RetryConfig,
    Webhook,
};
use crate::{Error, Result};

/// Read the registry tables and reconstruct a `Config`.
///
/// The result is deterministic (sorted by name / role / action) so YAML diffs
/// stay stable.
#[allow(clippy::too_many_lines)] // straight-line query + collect per registry table; splitting would just shuffle SQL
pub async fn export(pool: &PgPool) -> Result<Config> {
    #[allow(clippy::type_complexity)] // one-shot sqlx tuple row; naming it adds no clarity
    let resource_rows: Vec<(Uuid, String, Option<String>, bool, bool, bool)> = sqlx::query_as(
        r"SELECT id, name, description, enabled, read_only, allow_anonymous_access
               FROM sn_resources ORDER BY name",
    )
    .fetch_all(pool)
    .await?;

    let mut resources = Vec::with_capacity(resource_rows.len());
    let mut id_to_name: HashMap<Uuid, String> = HashMap::with_capacity(resource_rows.len());
    for (id, name, description, enabled, read_only, allow_anonymous_access) in resource_rows {
        id_to_name.insert(id, name.clone());
        resources.push(Resource {
            name,
            description,
            enabled,
            read_only,
            allow_anonymous_access,
        });
    }

    let field_rows: Vec<FieldRow> = sqlx::query_as(
        r"SELECT resource_id, name, field_type, required, sortable, searchable, is_unique,
                  display_name, description, content_type, default_value, enum_values,
                  validations, generated_from, relations
           FROM sn_fields ORDER BY resource_id, name",
    )
    .fetch_all(pool)
    .await?;

    let mut fields = Vec::with_capacity(field_rows.len());
    for row in field_rows {
        let resource_name = id_to_name
            .get(&row.resource_id)
            .ok_or_else(|| Error::DanglingForeignKey {
                table: "sn_fields",
                resource_id: row.resource_id,
            })?
            .clone();
        let ty = FieldType::parse(&row.field_type)
            .ok_or_else(|| Error::UnknownFieldType(row.field_type.clone()))?;
        let enum_values: Vec<String> = row
            .enum_values
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let validations: Vec<Value> = row
            .validations
            .as_ref()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let generated_from: Option<GeneratedFrom> = row
            .generated_from
            .as_ref()
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?;
        let relations: Option<Relation> = row
            .relations
            .as_ref()
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?;

        fields.push(Field {
            resource_name,
            name: row.name,
            ty,
            required: row.required,
            sortable: row.sortable,
            searchable: row.searchable,
            unique: row.is_unique,
            display_name: row.display_name,
            description: row.description,
            content_type: row.content_type,
            default_value: row.default_value.unwrap_or(Value::Null),
            enum_values,
            validations,
            generated_from,
            relations,
        });
    }

    let permission_rows: Vec<PermissionRow> = sqlx::query_as(
        r"SELECT resource_id, role, action, fields, filters, checks
           FROM sn_permissions ORDER BY resource_id, role, action",
    )
    .fetch_all(pool)
    .await?;

    let mut permissions = Vec::with_capacity(permission_rows.len());
    for row in permission_rows {
        let resource_name = id_to_name
            .get(&row.resource_id)
            .ok_or_else(|| Error::DanglingForeignKey {
                table: "sn_permissions",
                resource_id: row.resource_id,
            })?
            .clone();
        let action =
            Action::parse(&row.action).ok_or_else(|| Error::UnknownAction(row.action.clone()))?;
        let fields_list: Vec<String> = serde_json::from_value(row.fields)?;
        let filters: Vec<Value> = row
            .filters
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let checks: Vec<Value> = row
            .checks
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();

        permissions.push(Permission {
            resource_name,
            role: row.role,
            action,
            fields: fields_list,
            filters,
            checks,
        });
    }

    let webhook_rows: Vec<WebhookRow> = sqlx::query_as(
        r"SELECT name, url, event_pattern, enabled, headers, retry_config, field_ids
           FROM sn_webhooks ORDER BY name",
    )
    .fetch_all(pool)
    .await?;

    let mut webhooks = Vec::with_capacity(webhook_rows.len());
    for row in webhook_rows {
        let headers: Option<IndexMap<String, String>> = row
            .headers
            .filter(|v| !v.is_null())
            .map(serde_json::from_value)
            .transpose()?;
        let retry_config: Option<RetryConfig> = row
            .retry_config
            .filter(|v| !v.is_null())
            .map(serde_json::from_value)
            .transpose()?;
        let field_ids: Option<Vec<String>> = row
            .field_ids
            .filter(|v| !v.is_null())
            .map(serde_json::from_value)
            .transpose()?;

        webhooks.push(Webhook {
            name: row.name,
            url: row.url,
            event_pattern: row.event_pattern,
            enabled: row.enabled,
            headers,
            retry_config,
            field_ids,
        });
    }

    Ok(Config {
        resources,
        fields,
        permissions,
        webhooks,
    })
}

/// Convenience: export and serialize directly to a YAML string.
pub async fn export_yaml(pool: &PgPool) -> Result<String> {
    let cfg = export(pool).await?;
    Ok(serde_yaml_ng::to_string(&cfg)?)
}

#[allow(clippy::struct_excessive_bools)] // mirrors `sn_fields` row 1:1
#[derive(sqlx::FromRow)]
struct FieldRow {
    resource_id: Uuid,
    name: String,
    field_type: String,
    required: bool,
    sortable: bool,
    searchable: bool,
    is_unique: bool,
    display_name: Option<String>,
    description: Option<String>,
    content_type: Option<String>,
    default_value: Option<Value>,
    enum_values: Option<Value>,
    validations: Option<Value>,
    generated_from: Option<Value>,
    relations: Option<Value>,
}

#[derive(sqlx::FromRow)]
struct PermissionRow {
    resource_id: Uuid,
    role: String,
    action: String,
    fields: Value,
    filters: Option<Value>,
    checks: Option<Value>,
}

#[derive(sqlx::FromRow)]
struct WebhookRow {
    name: String,
    url: String,
    event_pattern: String,
    enabled: bool,
    headers: Option<Value>,
    retry_config: Option<Value>,
    field_ids: Option<Value>,
}
