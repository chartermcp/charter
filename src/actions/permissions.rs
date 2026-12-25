//! Granting, changing and revoking role permissions.

use laravel::model::update;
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

pub async fn grant(role: &Role, resource: &Resource, action: Action, rules: Rules) -> laravel::Result<Permission> {
    if Permission::find_for(role.id, resource.id, action).await?.is_some() {
        return Err(laravel::Error::msg(format!(
            "permission already exists for role `{}`, resource `{}`, action `{}`",
            role.name, resource.name, action
        )));
    }

    let description = optional_description(rules.description)?;

    role.give_permission_to(resource, action, rules.fields, rules.filters, rules.checks, description)
        .await
}

pub async fn update(id: Uuid, rules: Rules) -> laravel::Result<Permission> {
    let mut permission = Permission::query()
        .filter(Permission::id.eq(id))
        .first_or_fail()
        .await?;

    let description = optional_description(rules.description)?;
    let fields = Value::Array(rules.fields.into_iter().map(Value::String).collect());

    Permission::validate_payload(&fields, rules.filters.as_ref(), rules.checks.as_ref())
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    let resource = Resource::query()
        .filter(Resource::id.eq(permission.resource_id))
        .first_or_fail()
        .await?;
    Permission::refuse_sensitive_rules(&resource, rules.filters.as_ref(), rules.checks.as_ref()).await?;

    update!(permission {
        fields: fields,
        filters: rules.filters,
        checks: rules.checks,
        description: description,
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
