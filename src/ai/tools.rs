//! Read-only Assistant tools.
//!
//! Record tools go through the same [`Grant`] authorization as `/v1` and the MCP record tools, so
//! permission filters and readable fields apply. Schema details for users, roles, permissions and
//! configuration are limited to operators.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use laravel::ai;
use laravel::http::StatusCode;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::ai::Identity;
use crate::models::{Permission, Role, User};
use crate::support::api::authorized::{Caller, Grant, record_id};
use crate::support::api::document;
use crate::support::api::query::Param;
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::{Action, Claims};
use crate::support::registry::{Registry, ResourceDef, Snapshot};
use crate::support::sensitive::MASK;

const OPERATOR_SCHEMAS: [&str; 4] = ["users", "roles", "permissions", "configuration"];

#[derive(Debug)]
pub struct AssistantAgent {
    claims: Claims,
    pub operator: bool,
    pub role_ids: Vec<Uuid>,
    pub provider: ai::ProviderTarget,
}

impl AssistantAgent {
    pub async fn new(identity: &Identity, provider: ai::ProviderTarget) -> laravel::Result<Self> {
        let admin_role = &crate::support::auth_gates::charter().admin_role;

        // The local operator already administers the registry, so it reads what the admin role may
        // read. It has no user id, so filters that compare with the caller's id match no rows.
        let (roles, claims, operator) = match identity {
            Identity::User(user) => {
                let roles = user.live_roles().await?;
                let operator = roles.iter().any(|role| &role.name == admin_role);
                (roles, Claims::for_user(user), operator)
            }
            Identity::LocalCli => {
                let roles = Role::find_live_by_name(admin_role).await?.into_iter().collect();
                (roles, Claims::default(), true)
            }
        };

        let mut role_ids = roles.iter().map(|role| role.id).collect::<Vec<_>>();
        role_ids.sort_unstable();
        role_ids.dedup();

        Ok(Self {
            claims,
            operator,
            role_ids,
            provider,
        })
    }

    fn caller(&self) -> Caller {
        Caller {
            role_ids: self.role_ids.clone(),
            claims: self.claims.clone(),
        }
    }

    async fn snapshot(&self) -> laravel::Result<Arc<Snapshot>> {
        laravel::resolve::<Registry>().await?.snapshot().await
    }

    async fn resource(&self, name: &str) -> laravel::Result<Arc<ResourceDef>> {
        self.snapshot()
            .await?
            .resource(name.trim())
            .filter(|resource| resource.enabled)
            .ok_or_else(|| rejected(ApiError::not_found(format!("resource `{name}` does not exist"))))
    }

    fn can_read(&self, resource: &ResourceDef) -> bool {
        resource.grant(Action::Read, &self.role_ids).is_some()
    }
}

fn rejected(errors: impl Into<ApiErrors>) -> laravel::Error {
    let errors = errors.into();
    let status = errors
        .errors()
        .first()
        .map_or(StatusCode::BAD_REQUEST, |error| error.status);
    let details = errors
        .errors()
        .iter()
        .map(|error| error.detail.as_str())
        .collect::<Vec<_>>();

    laravel::abort_with(status, details.join("; "))
}

fn operator_only() -> laravel::Error {
    laravel::abort_with(
        403,
        "schema details for users, roles, permissions and configuration are available only to operators",
    )
}

fn field_json(field: &crate::support::registry::FieldDef) -> Value {
    json!({
        "name": field.name,
        "type": field.kind.as_str(),
        "display_name": field.display_name,
        "description": field.description,
        "required": field.required,
        "sensitive": field.sensitive,
        "enum_values": field.enum_values,
        "relation": field.relation.as_ref().map(|relation| relation.resource.clone()),
    })
}

/// List the resources you can read, with a short description of each.
#[ai::tool]
pub async fn list_resources(agent: &AssistantAgent) -> laravel::Result<Value> {
    let snapshot = agent.snapshot().await?;
    let mut resources = snapshot
        .resources()
        .filter(|resource| resource.enabled)
        .filter(|resource| agent.operator || agent.can_read(resource))
        .map(|resource| {
            json!({
                "name": resource.name,
                "description": resource.description,
                "read_only": resource.read_only,
            })
        })
        .collect::<Vec<_>>();

    resources.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));

    let mut result = json!({ "resources": resources });

    if agent.operator {
        result["management"] = json!(OPERATOR_SCHEMAS);
    }

    Ok(result)
}

/// Describe a resource and the fields attached to it, including whether a field is sensitive.
/// Operators can also describe `users`, `roles`, `permissions` and `configuration`.
#[ai::tool]
pub async fn describe_resource(
    agent: &AssistantAgent,
    /// The resource name.
    resource: String,
) -> laravel::Result<Value> {
    let name = resource.trim().to_ascii_lowercase();

    if OPERATOR_SCHEMAS.contains(&name.as_str()) {
        if !agent.operator {
            return Err(operator_only());
        }

        return operator_schema(&name).await;
    }

    let resource = agent.resource(&name).await?;

    let grant = if agent.operator {
        None
    } else {
        let Some(permission) = resource.grant(Action::Read, &agent.role_ids) else {
            return Err(rejected(ApiError::forbidden(format!(
                "reading {} is not allowed for your role",
                resource.name
            ))));
        };
        Some(permission)
    };
    let visible: Option<HashSet<&str>> = grant
        .as_ref()
        .map(|permission| permission.fields.iter().map(String::as_str).collect());

    let mut fields = Vec::with_capacity(resource.fields.len());
    let mut sensitive_fields = Vec::new();
    for field in &resource.fields {
        if visible
            .as_ref()
            .is_some_and(|visible| !visible.contains(field.name.as_str()))
        {
            continue;
        }
        if field.sensitive {
            sensitive_fields.push(field.name.as_str());
        }
        fields.push(field_json(field));
    }

    let mut payload = json!({
        "resource": {
            "name": resource.name,
            "description": resource.description,
            "read_only": resource.read_only,
            "enabled": resource.enabled,
        },
        "fields": fields,
        "system_fields": ["id", "created_at", "updated_at"],
    });

    if !sensitive_fields.is_empty() {
        payload["sensitive_fields"] = json!(sensitive_fields);
        payload["reads"] = json!(format!(
            "Sensitive fields are returned as `{MASK}` when a value is stored, or null when the stored value is null. Assistant never reveals plaintext."
        ));
    }

    Ok(payload)
}

async fn operator_schema(name: &str) -> laravel::Result<Value> {
    match name {
        "users" => {
            let users = User::query().order_by(User::email).get().await?;
            let mut items = Vec::with_capacity(users.len());

            for user in &users {
                let roles = user
                    .live_roles()
                    .await?
                    .into_iter()
                    .map(|role| role.name)
                    .collect::<Vec<_>>();

                items.push(json!({
                    "id": user.id,
                    "name": user.name,
                    "email": user.email,
                    "roles": roles,
                }));
            }

            Ok(json!({
                "fields": ["id", "name", "email", "email_verified_at", "roles", "created_at", "updated_at"],
                "users": items,
            }))
        }
        "roles" => {
            let roles = Role::all_live().await?;

            Ok(json!({
                "fields": ["id", "name", "description", "created_at", "updated_at"],
                "roles": roles.iter().map(|role| json!({
                    "id": role.id,
                    "name": role.name,
                    "description": role.description,
                })).collect::<Vec<_>>(),
            }))
        }
        "permissions" => {
            let permissions = Permission::query().get().await?;
            let roles = Role::all_live().await?;
            let resources = crate::models::Resource::all_live().await?;
            let role_names: HashMap<_, _> = roles.iter().map(|role| (role.id, role.name.as_str())).collect();
            let resource_names: HashMap<_, _> = resources
                .iter()
                .map(|resource| (resource.id, resource.name.as_str()))
                .collect();

            Ok(json!({
                "fields": ["id", "role_id", "resource_id", "action", "fields", "filters", "checks", "description"],
                "permissions": permissions.iter().map(|permission| json!({
                    "id": permission.id,
                    "role": role_names.get(&permission.role_id).copied(),
                    "resource": resource_names.get(&permission.resource_id).copied(),
                    "action": permission.action,
                    "fields": permission.fields,
                    "filters": permission.filters,
                    "checks": permission.checks,
                })).collect::<Vec<_>>(),
            }))
        }
        _ => Ok(json!({
            "configuration": crate::actions::config::export().await?,
        })),
    }
}

fn list_params(
    filter: Option<&Value>,
    sort: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    fields: Option<&[String]>,
) -> laravel::Result<Vec<(String, Param)>> {
    let mut params = Vec::new();

    for (key, value) in filter.and_then(Value::as_object).into_iter().flatten() {
        if matches!(key.as_str(), "fields" | "include" | "_sort" | "_limit" | "_offset") {
            return Err(rejected(ApiError::invalid_query_param(
                key,
                format!("`{key}` is not a filter; use the tool's own arguments for sorting, paging and fields"),
            )));
        }

        let param = match value {
            Value::Array(values) => Param::List(values.iter().map(filter_text).collect()),
            other => Param::Text(filter_text(other)),
        };

        params.push((key.clone(), param));
    }

    params.extend(sort.map(|sort| ("_sort".to_string(), Param::Text(sort))));
    params.extend(limit.map(|limit| ("_limit".to_string(), Param::Text(limit.to_string()))));
    params.extend(offset.map(|offset| ("_offset".to_string(), Param::Text(offset.to_string()))));
    params.extend(fields.map(|fields| ("fields".to_string(), Param::Text(fields.join(",")))));

    Ok(params)
}

fn filter_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// List the records of a resource you can read, with optional filters, sorting and paging.
/// Sensitive fields are returned masked.
#[ai::tool]
pub async fn list_records(
    agent: &AssistantAgent,
    /// The resource to list.
    resource: String,
    /// Filters keyed `field__operator`, such as `{"title__contains": "launch"}`. A bare field name means `eq`.
    filter: Option<Value>,
    /// A sortable field, `id`, `created_at` or `updated_at`; prefix with `-` to sort descending.
    sort: Option<String>,
    /// How many records to return, from 1 to 1000. Defaults to 100.
    limit: Option<i64>,
    /// How many records to skip. Defaults to 0.
    offset: Option<i64>,
    /// Only return these fields. Defaults to every field you may read.
    fields: Option<Vec<String>>,
) -> laravel::Result<Value> {
    let resource = agent.resource(&resource).await?;
    if filter
        .as_ref()
        .is_some_and(|filter| !filter.is_object() && !filter.is_null())
    {
        return Err(rejected(ApiError::invalid_query_param(
            "filter",
            "`filter` must be an object keyed by `field__operator`",
        )));
    }

    let params = list_params(filter.as_ref(), sort, limit, offset, fields.as_deref())?;
    let access = Grant::check(resource, Action::Read, agent.caller(), false)
        .map_err(rejected)?
        .list_params(params)
        .map_err(rejected)?;

    let (statement, query) = access.list()?;
    let rows = statement.query()?.select().await?;

    document::page(&access.resource, &rows, query, false)
}

/// Show one record of a resource you can read. Sensitive fields are returned masked.
#[ai::tool]
pub async fn show_record(
    agent: &AssistantAgent,
    /// The resource the record belongs to.
    resource: String,
    /// The record id.
    id: String,
    /// Only return these fields. Defaults to every field you may read.
    fields: Option<Vec<String>>,
) -> laravel::Result<Value> {
    let resource = agent.resource(&resource).await?;
    let id = record_id(&resource, &id).map_err(rejected)?;

    let query = fields
        .map(|fields| {
            form_urlencoded::Serializer::new(String::new())
                .append_pair("fields", &fields.join(","))
                .finish()
        })
        .unwrap_or_default();

    let access = Grant::check(resource, Action::Read, agent.caller(), true)
        .map_err(rejected)?
        .show(id, Some(&query))
        .map_err(rejected)?;

    let row = access.show()?.query()?.select_one().await?;

    document::found(&access.resource, row.as_ref(), false)?.ok_or_else(|| rejected(document::missing(&access.resource)))
}
