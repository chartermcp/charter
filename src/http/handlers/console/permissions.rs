use std::collections::HashMap;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::Value;

use crate::actions::permissions::{self, Rules};
use crate::models::{Permission, Resource, Role};
use crate::support::auth_gates;
use crate::support::authz::{ALL_FIELDS, Action};
use crate::support::registry::PUBLIC_ROLE;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RoleRow {
    id: Uuid,
    name: String,
    description: Option<String>,
    user_count: u64,
    is_admin: bool,
    is_anonymous: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MatrixResource {
    id: Uuid,
    name: String,
    enabled: bool,
    read_only: bool,
    allow_anonymous_access: bool,
    fields: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionRow {
    id: Uuid,
    role_id: Uuid,
    resource_id: Uuid,
    resource_name: String,
    action: String,
    fields: Vec<String>,
    filters: Option<Value>,
    checks: Option<Value>,
    description: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct GrantPermissionInput {
    #[validate(required)]
    pub role_id: Uuid,
    #[validate(required)]
    pub resource_id: Uuid,
    #[validate(required)]
    pub action: String,
    #[serde(default)]
    pub all_fields: bool,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub filters_json: Option<String>,
    #[serde(default)]
    pub checks_json: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdatePermissionInput {
    #[serde(default)]
    pub all_fields: bool,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub filters_json: Option<String>,
    #[serde(default)]
    pub checks_json: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[laravel::query]
pub struct PermissionsQuery {
    #[serde(default)]
    pub role: Option<String>,
}

pub async fn index(Query(query): Query<PermissionsQuery>) -> laravel::Result<Page> {
    let admin_role = auth_gates::charter().admin_role;
    let roles_models = Role::all_live().await?;
    let mut roles = Vec::with_capacity(roles_models.len());

    for role in roles_models {
        let user_count = role.users().query().count().await?;
        roles.push(RoleRow {
            is_admin: role.name == admin_role,
            is_anonymous: role.name == PUBLIC_ROLE,
            id: role.id,
            name: role.name,
            description: role.description,
            user_count,
        });
    }

    let mut live_resources = Resource::all_live().await?;
    live_resources.sort_by(|left, right| left.name.cmp(&right.name));

    let mut resource_names = HashMap::with_capacity(live_resources.len());
    let mut resources = Vec::with_capacity(live_resources.len());
    for resource in live_resources {
        resource_names.insert(resource.id, resource.name.clone());
        let mut fields = resource
            .fields()
            .joined()
            .get()
            .await?
            .into_iter()
            .filter(|field| field.deleted_at.is_none())
            .map(|field| field.model.name)
            .collect::<Vec<_>>();
        fields.sort();
        resources.push(MatrixResource {
            id: resource.id,
            name: resource.name,
            enabled: resource.enabled,
            read_only: resource.read_only,
            allow_anonymous_access: resource.allow_anonymous_access,
            fields,
        });
    }

    let permissions = Permission::query()
        .get()
        .await?
        .into_iter()
        .filter_map(|permission| {
            let resource_name = resource_names.get(&permission.resource_id)?.clone();
            let fields = permission.field_names().unwrap_or_default();
            Some(PermissionRow {
                id: permission.id,
                role_id: permission.role_id,
                resource_id: permission.resource_id,
                resource_name,
                action: permission.action.to_string(),
                fields,
                filters: permission.filters,
                checks: permission.checks,
                description: permission.description,
            })
        })
        .collect::<Vec<_>>();

    let selected_role = query
        .role
        .filter(|name| roles.iter().any(|role| role.name == *name))
        .or_else(|| roles.first().map(|role| role.name.clone()));

    Ok(inertia::render(
        "console/permissions/Index",
        props! {
            roles => roles,
            resources => resources,
            permissions => permissions,
            selectedRole => selected_role,
        },
    ))
}

pub async fn store(Valid(input): Valid<GrantPermissionInput>) -> laravel::Result<Redirect> {
    let role = Role::find_live_or_fail(input.role_id).await?;
    let resource = Resource::find_live_or_fail(input.resource_id).await?;
    let action: Action = match input.action.parse() {
        Ok(action) => action,
        Err(error) => invalid!(action => error.to_string()),
    };

    let rules = build_rules(
        input.all_fields,
        input.fields,
        input.filters_json.as_deref(),
        input.checks_json.as_deref(),
        input.description,
    )?;

    if let Err(error) = permissions::grant(&role, &resource, action, rules).await {
        invalid!(fields => error.to_string());
    }

    inertia::flash(
        "toast",
        format!("Granted `{action}` on `{}` to `{}`.", resource.name, role.name),
    )?;

    Ok(Redirect::to(format!("/console/permissions?role={}", role.name)))
}

pub async fn update(Params(id): Params<Uuid>, Valid(input): Valid<UpdatePermissionInput>) -> laravel::Result<Redirect> {
    let rules = build_rules(
        input.all_fields,
        input.fields,
        input.filters_json.as_deref(),
        input.checks_json.as_deref(),
        input.description,
    )?;

    let updated = match permissions::update(id, rules).await {
        Ok(permission) => permission,
        Err(error) => invalid!(fields => error.to_string()),
    };

    let role = Role::query()
        .filter(Role::id.eq(updated.role_id) & Role::deleted_at.is_null())
        .first()
        .await?;
    inertia::flash("toast", "Saved permission rule.")?;

    if let Some(role) = role {
        Ok(Redirect::to(format!("/console/permissions?role={}", role.name)))
    } else {
        Ok(Redirect::to("/console/permissions"))
    }
}

pub async fn destroy(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    let revoked = permissions::revoke(id).await?;
    let role = Role::query()
        .filter(Role::id.eq(revoked.role_id) & Role::deleted_at.is_null())
        .first()
        .await?;
    inertia::flash("toast", "Revoked permission access.")?;

    if let Some(role) = role {
        Ok(Redirect::to(format!("/console/permissions?role={}", role.name)))
    } else {
        Ok(Redirect::to("/console/permissions"))
    }
}

fn build_rules(
    all_fields: bool,
    fields: Vec<String>,
    filters_json: Option<&str>,
    checks_json: Option<&str>,
    description: Option<String>,
) -> laravel::Result<Rules> {
    let resolved_fields = if all_fields {
        vec![ALL_FIELDS.to_string()]
    } else {
        fields
    };

    let filters = match permissions::parse_optional_json_array(filters_json.unwrap_or(""), "filters") {
        Ok(value) => value,
        Err(error) => invalid!(filters_json => error),
    };
    let checks = match permissions::parse_optional_json_array(checks_json.unwrap_or(""), "checks") {
        Ok(value) => value,
        Err(error) => invalid!(checks_json => error),
    };

    Ok(Rules {
        fields: resolved_fields,
        filters,
        checks,
        description: description.map(|value| value.trim().to_string()),
    })
}
