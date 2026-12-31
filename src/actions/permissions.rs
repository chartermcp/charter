//! Granting, changing and revoking role permissions.

use std::collections::HashMap;

use laravel::model::{create, update};
use laravel::str::Uuid;
use serde_json::Value;

use crate::actions::resources::optional_description;
use crate::models::{Permission, Resource, Role};
use crate::support::authz::Action;
use crate::support::names;

#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub fields: Vec<String>,
    pub filters: Option<Value>,
    pub checks: Option<Value>,
    pub description: Option<String>,
}

/// A permission with the names of its role and resource.
pub struct ListedPermission {
    pub permission: Permission,
    pub role: String,
    pub resource: String,
}

/// Permissions whose role and resource still exist, optionally narrowed to one of either.
pub async fn list(role_id: Option<Uuid>, resource_id: Option<Uuid>) -> laravel::Result<Vec<ListedPermission>> {
    let (permissions, roles, resources) = tokio::try_join!(
        Permission::query()
            .filter(role_id.map(|id| Permission::role_id.eq(id)))
            .filter(resource_id.map(|id| Permission::resource_id.eq(id)))
            .order_by(Permission::role_id)
            .order_by(Permission::resource_id)
            .order_by(Permission::action)
            .get(),
        Role::all_live(),
        Resource::all_live(),
    )?;

    let roles = roles
        .into_iter()
        .map(|role| (role.id, role.name))
        .collect::<HashMap<_, _>>();
    let resources = resources
        .into_iter()
        .map(|resource| (resource.id, resource.name))
        .collect::<HashMap<_, _>>();

    Ok(permissions
        .into_iter()
        .filter_map(|permission| {
            Some(ListedPermission {
                role: roles.get(&permission.role_id)?.clone(),
                resource: resources.get(&permission.resource_id)?.clone(),
                permission,
            })
        })
        .collect())
}

/// Check rules for a permission on `resource` and return them as they will be stored.
pub async fn validate(resource: &Resource, mut rules: Rules) -> laravel::Result<Rules> {
    rules.description = optional_description(rules.description)?;

    Permission::validate_payload(
        &fields_json(&rules.fields),
        rules.filters.as_ref(),
        rules.checks.as_ref(),
    )
    .map_err(|error| laravel::Error::msg(error.to_string()))?;

    if rules.filters.is_some() || rules.checks.is_some() {
        Permission::refuse_sensitive_rules(resource, rules.filters.as_ref(), rules.checks.as_ref()).await?;
    }

    Ok(rules)
}

pub async fn grant(role: &Role, resource: &Resource, action: Action, rules: Rules) -> laravel::Result<Permission> {
    if Permission::find_for(role.id, resource.id, action).await?.is_some() {
        return Err(laravel::Error::msg(format!(
            "permission already exists for role `{}`, resource `{}`, action `{}`",
            role.name, resource.name, action
        )));
    }

    let rules = validate(resource, rules).await?;

    create!(Permission {
        role_id: role.id,
        resource_id: resource.id,
        action: action,
        fields: fields_json(&rules.fields),
        filters: rules.filters,
        checks: rules.checks,
        description: rules.description,
        created_at: laravel::now(),
        updated_at: laravel::now(),
    })
    .await
}

pub async fn update(id: Uuid, rules: Rules) -> laravel::Result<Permission> {
    let mut permission = Permission::query()
        .filter(Permission::id.eq(id))
        .first_or_fail()
        .await?;
    let resource = Resource::query()
        .filter(Resource::id.eq(permission.resource_id))
        .first_or_fail()
        .await?;

    let rules = validate(&resource, rules).await?;

    update!(permission {
        fields: fields_json(&rules.fields),
        filters: rules.filters,
        checks: rules.checks,
        description: rules.description,
        updated_at: laravel::now(),
    })
    .await?;

    Ok(permission)
}

pub async fn revoke(id: Uuid) -> laravel::Result<Permission> {
    let permission = Permission::query()
        .filter(Permission::id.eq(id))
        .first_or_fail()
        .await?;

    permission.clone().delete().await?;

    Ok(permission)
}

fn fields_json(fields: &[String]) -> Value {
    Value::Array(fields.iter().cloned().map(Value::String).collect())
}

/// Read `title,body`, or `[]` for no fields.
pub fn parse_fields_csv(raw: &str) -> Result<Vec<String>, String> {
    if raw.trim() == "[]" {
        return Ok(Vec::new());
    }

    let fields = raw
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();

    if fields.is_empty() {
        return Err(String::from("provide at least one field, or an empty JSON array `[]`"));
    }

    for field in &fields {
        names::validate_identifier(field)?;
    }

    Ok(fields)
}

/// Read a JSON array, treating blank text as none.
pub fn parse_optional_json_array(raw: &str, label: &str) -> Result<Option<Value>, String> {
    let raw = raw.trim();

    if raw.is_empty() {
        return Ok(None);
    }

    let value: Value = serde_json::from_str(raw).map_err(|error| format!("invalid {label} JSON: {error}"))?;

    if !value.is_array() {
        return Err(format!("{label} must be a JSON array"));
    }

    Ok(Some(value))
}
