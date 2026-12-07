use std::collections::HashMap;

use crate::db::Pool;
use indexmap::IndexMap;
use otel::DbOperation;
use serde_json::Value;
use uuid::Uuid;

use crate::registry_config::pool_sql::{DbUuid, pool_query_as};
use crate::registry_config::telemetry::{len_of, traced};
use crate::registry_config::types::{
    Action, Config, Field, FieldBinding, FieldType, GeneratedFrom, Permission, Relation, Resource, RetryConfig, Webhook,
};
use crate::registry_config::{Error, Result};

const RESOURCES_SQL: &str = r"SELECT id, name, description, enabled, read_only, allow_anonymous_access
           FROM metadata_resources ORDER BY name";

const FIELDS_SQL: &str = r"SELECT name, field_type, display_name, description, content_type,
              enum_values, relations
       FROM metadata_fields ORDER BY name";

const RESOURCE_FIELDS_SQL: &str = r"SELECT rf.resource_id, f.name, rf.required, rf.sortable,
              rf.searchable, rf.is_unique, rf.default_value, rf.validations, rf.generated_from,
              rf.unique_with
       FROM metadata_resource_fields rf JOIN metadata_fields f ON f.id = rf.field_id
       ORDER BY rf.resource_id, f.name";

const PERMISSIONS_SQL: &str = r"SELECT resource_id, role, action, fields, filters, checks
       FROM metadata_permissions ORDER BY resource_id, role, action";

const WEBHOOKS_SQL: &str = r"SELECT name, url, event_pattern, enabled, headers, retry_config, field_ids
       FROM metadata_webhooks ORDER BY name";

/// Read the registry tables and reconstruct a `Config`. See
/// [`crate::registry_config::Store::export`] for the public entry point.
#[expect(clippy::too_many_lines)] // straight-line query + collect per registry table; splitting would just shuffle SQL
pub(crate) async fn export(pool: &Pool, telemetry: &otel::Handle) -> Result<Config> {
    #[expect(clippy::type_complexity)] // one-shot sqlx tuple row; naming it adds no clarity
    let resource_rows: Vec<(DbUuid, String, Option<String>, bool, bool, bool)> = traced(
        telemetry,
        DbOperation::Select,
        "resources",
        RESOURCES_SQL,
        len_of,
        async {
            let rows = pool_query_as!(pool, RESOURCES_SQL).await?;
            Ok(rows)
        },
    )
    .await?;

    let mut resources = Vec::with_capacity(resource_rows.len());
    let mut id_to_name: HashMap<Uuid, String> = HashMap::with_capacity(resource_rows.len());
    let mut id_to_index: HashMap<Uuid, usize> = HashMap::with_capacity(resource_rows.len());
    let mut auth_users_ids = std::collections::HashSet::new();
    for (id, name, description, enabled, read_only, allow_anonymous_access) in resource_rows {
        let id = Uuid::from(id);
        id_to_name.insert(id, name.clone());
        // Built-in auth_users is not part of the config file surface.
        if crate::registry::auth_users::is_auth_users(&name) {
            auth_users_ids.insert(id);
            continue;
        }
        let index = resources.len();
        id_to_index.insert(id, index);
        resources.push(Resource {
            name,
            description,
            enabled,
            read_only,
            allow_anonymous_access,
            fields: Vec::new(),
        });
    }

    let field_def_rows: Vec<FieldDefRow> =
        traced(telemetry, DbOperation::Select, "fields", FIELDS_SQL, len_of, async {
            let rows = pool_query_as!(pool, FIELDS_SQL).await?;
            Ok(rows)
        })
        .await?;

    let resource_field_rows: Vec<ResourceFieldRow> = traced(
        telemetry,
        DbOperation::Select,
        "resource_fields",
        RESOURCE_FIELDS_SQL,
        len_of,
        async {
            let rows = pool_query_as!(pool, RESOURCE_FIELDS_SQL).await?;
            Ok(rows)
        },
    )
    .await?;

    let mut app_field_names = std::collections::HashSet::new();
    let mut auth_only_field_names = std::collections::HashSet::new();
    for row in &resource_field_rows {
        let resource_id = Uuid::from(row.resource_id);
        if auth_users_ids.contains(&resource_id) {
            auth_only_field_names.insert(row.name.clone());
        } else {
            app_field_names.insert(row.name.clone());
        }
    }
    // Fields that appear only on auth_users stay out of the config export.
    auth_only_field_names.retain(|name| !app_field_names.contains(name));

    let mut fields = Vec::with_capacity(field_def_rows.len());
    for row in field_def_rows {
        if auth_only_field_names.contains(&row.name) {
            continue;
        }
        let ty = FieldType::parse(&row.field_type).ok_or_else(|| Error::UnknownFieldType(row.field_type.clone()))?;
        let enum_values: Vec<String> = row
            .enum_values
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let relations: Option<Relation> = row
            .relations
            .as_ref()
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?;

        fields.push(Field {
            name: row.name,
            ty,
            display_name: row.display_name,
            description: row.description,
            content_type: row.content_type,
            enum_values,
            relations,
        });
    }

    for row in resource_field_rows {
        let resource_id = Uuid::from(row.resource_id);
        if auth_users_ids.contains(&resource_id) {
            continue;
        }
        let index = *id_to_index.get(&resource_id).ok_or_else(|| Error::DanglingForeignKey {
            table: "resource_fields",
            resource_id,
        })?;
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

        let unique_with: Vec<String> = row
            .unique_with
            .as_ref()
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        resources[index].fields.push(FieldBinding {
            field: row.name,
            required: row.required,
            sortable: row.sortable,
            searchable: row.searchable,
            unique: row.is_unique,
            unique_with,
            default_value: row.default_value.unwrap_or(Value::Null),
            validations,
            generated_from,
        });
    }

    let permission_rows: Vec<PermissionRow> = traced(
        telemetry,
        DbOperation::Select,
        "permissions",
        PERMISSIONS_SQL,
        len_of,
        async {
            let rows = pool_query_as!(pool, PERMISSIONS_SQL).await?;
            Ok(rows)
        },
    )
    .await?;

    let mut permissions = Vec::with_capacity(permission_rows.len());
    for row in permission_rows {
        let resource_id = Uuid::from(row.resource_id);
        if auth_users_ids.contains(&resource_id) {
            continue;
        }
        let resource_name = id_to_name
            .get(&resource_id)
            .ok_or_else(|| Error::DanglingForeignKey {
                table: "permissions",
                resource_id,
            })?
            .clone();
        let action = Action::parse(&row.action).ok_or_else(|| Error::UnknownAction(row.action.clone()))?;
        let fields_list: Vec<String> = serde_json::from_value(row.fields)?;
        let filters: Vec<Value> = row.filters.and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let checks: Vec<Value> = row.checks.and_then(|v| v.as_array().cloned()).unwrap_or_default();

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
            let rows = pool_query_as!(pool, WEBHOOKS_SQL).await?;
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

#[derive(sqlx::FromRow)]
struct FieldDefRow {
    name: String,
    field_type: String,
    display_name: Option<String>,
    description: Option<String>,
    content_type: Option<String>,
    enum_values: Option<Value>,
    relations: Option<Value>,
}

#[expect(clippy::struct_excessive_bools)] // mirrors the `resource_fields` row 1:1
#[derive(sqlx::FromRow)]
struct ResourceFieldRow {
    resource_id: DbUuid,
    name: String,
    required: bool,
    sortable: bool,
    searchable: bool,
    is_unique: bool,
    default_value: Option<Value>,
    validations: Option<Value>,
    generated_from: Option<Value>,
    unique_with: Option<Value>,
}

#[derive(sqlx::FromRow)]
struct PermissionRow {
    resource_id: DbUuid,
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
