use std::collections::HashMap;

use indexmap::IndexMap;
use otel::DbOperation;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::telemetry::{len_of, traced};
use crate::types::{
    Action, Config, Field, FieldType, GeneratedFrom, Permission, Relation, Resource, RetryConfig,
    Webhook,
};
use crate::{Error, Result};

const RESOURCES_SQL: &str = r"SELECT id, name, description, enabled, read_only, allow_anonymous_access
           FROM metadata_resources ORDER BY name";

const FIELDS_SQL: &str = r"SELECT resource_id, name, field_type, required, sortable, searchable, is_unique,
              display_name, description, content_type, default_value, enum_values,
              validations, generated_from, relations
       FROM metadata_fields ORDER BY resource_id, name";

const PERMISSIONS_SQL: &str = r"SELECT resource_id, role, action, fields, filters, checks
       FROM metadata_permissions ORDER BY resource_id, role, action";

const WEBHOOKS_SQL: &str = r"SELECT name, url, event_pattern, enabled, headers, retry_config, field_ids
       FROM metadata_webhooks ORDER BY name";

/// Read the registry tables and reconstruct a `Config`. See
/// [`crate::Store::export`] for the public entry point.
#[expect(clippy::too_many_lines)] // straight-line query + collect per registry table; splitting would just shuffle SQL
pub(crate) async fn export(pool: &PgPool, telemetry: &otel::Handle) -> Result<Config> {
    #[expect(clippy::type_complexity)] // one-shot sqlx tuple row; naming it adds no clarity
    let resource_rows: Vec<(Uuid, String, Option<String>, bool, bool, bool)> = traced(
        telemetry,
        DbOperation::Select,
        "resources",
        RESOURCES_SQL,
        len_of,
        async {
            let rows = sqlx::query_as(RESOURCES_SQL).fetch_all(pool).await?;
            Ok(rows)
        },
    )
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

    let field_rows: Vec<FieldRow> = traced(
        telemetry,
        DbOperation::Select,
        "fields",
        FIELDS_SQL,
        len_of,
        async {
            let rows = sqlx::query_as(FIELDS_SQL).fetch_all(pool).await?;
            Ok(rows)
        },
    )
    .await?;

    let mut fields = Vec::with_capacity(field_rows.len());
    for row in field_rows {
        let resource_name = id_to_name
            .get(&row.resource_id)
            .ok_or_else(|| Error::DanglingForeignKey {
                table: "fields",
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

    let permission_rows: Vec<PermissionRow> = traced(
        telemetry,
        DbOperation::Select,
        "permissions",
        PERMISSIONS_SQL,
        len_of,
        async {
            let rows = sqlx::query_as(PERMISSIONS_SQL).fetch_all(pool).await?;
            Ok(rows)
        },
    )
    .await?;

    let mut permissions = Vec::with_capacity(permission_rows.len());
    for row in permission_rows {
        let resource_name = id_to_name
            .get(&row.resource_id)
            .ok_or_else(|| Error::DanglingForeignKey {
                table: "permissions",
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

    let webhook_rows: Vec<WebhookRow> = traced(
        telemetry,
        DbOperation::Select,
        "webhooks",
        WEBHOOKS_SQL,
        len_of,
        async {
            let rows = sqlx::query_as(WEBHOOKS_SQL).fetch_all(pool).await?;
            Ok(rows)
        },
    )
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

/// Convenience: export and serialize directly to a YAML string. See
/// [`crate::Store::export_yaml`] for the public entry point.
pub(crate) async fn export_yaml(pool: &PgPool, telemetry: &otel::Handle) -> Result<String> {
    let cfg = export(pool, telemetry).await?;
    Ok(serde_yaml_ng::to_string(&cfg)?)
}

#[expect(clippy::struct_excessive_bools)] // mirrors `fields` row 1:1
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
