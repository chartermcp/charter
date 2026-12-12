use std::collections::HashMap;

use laravel::str::Uuid;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Charter, listing, lookup, message, to_json};
use crate::actions::permissions::{self, Rules};
use crate::models::{Permission, Resource, Role};
use crate::support::authz::Action;

#[derive(Deserialize, JsonSchema)]
struct PermissionRef {
    /// The permission id.
    id: String,
}

#[derive(Deserialize, JsonSchema)]
struct ListPermissions {
    /// Only permissions on this resource, by id or name.
    resource: Option<String>,
    /// Only permissions granted to this role, by id or name.
    role: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct GrantPermission {
    /// The role that receives the permission, by id or name.
    role: String,
    /// The resource the permission applies to, by id or name.
    resource: String,
    /// A role holds one permission per resource and action.
    action: Action,
    /// The field names the role may use. An empty list grants none.
    fields: Vec<String>,
    /// A JSON array of filters limiting which rows the role can reach, such as
    /// `[{"field": "status", "operator": "eq", "value": "published"}]`. A filter compares to a literal
    /// `value` or to a caller `claim` such as `id`. Omit for all rows.
    filters: Option<Value>,
    /// A JSON array of checks that written values must pass, such as
    /// `[{"field": "author_id", "operator": "eq", "claim": "id"}]`. Omit for none.
    checks: Option<Value>,
    /// Up to 500 characters.
    description: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct UpdatePermission {
    /// The permission id.
    id: String,
    /// The new field names. Keeps the current fields when omitted.
    fields: Option<Vec<String>>,
    /// The new filters array. Keeps the current filters when omitted; an empty array clears them.
    filters: Option<Value>,
    /// The new checks array. Keeps the current checks when omitted; an empty array clears them.
    checks: Option<Value>,
    /// The new description. Keeps the current one when omitted; an empty string clears it.
    description: Option<String>,
}

#[tool_router(router = permissions_router, vis = "pub(super)")]
impl Charter {
    #[tool(
        description = "List permissions, optionally for one resource or role.",
        annotations(read_only_hint = true)
    )]
    async fn permissions_list(&self, Parameters(input): Parameters<ListPermissions>) -> CallToolResult {
        self.run(async {
            let mut query = Permission::query();

            if let Some(resource) = &input.resource {
                query = query.filter(Permission::resource_id.eq(lookup::resource(resource).await?.id));
            }

            if let Some(role) = &input.role {
                query = query.filter(Permission::role_id.eq(lookup::role(role).await?.id));
            }

            let permissions = query
                .order_by(Permission::role_id)
                .order_by(Permission::resource_id)
                .order_by(Permission::action)
                .get()
                .await?;

            let roles = Role::query()
                .get()
                .await?
                .into_iter()
                .map(|role| (role.id, role.name))
                .collect::<HashMap<_, _>>();
            let resources = Resource::query()
                .get()
                .await?
                .into_iter()
                .map(|resource| (resource.id, resource.name))
                .collect::<HashMap<_, _>>();

            let items = permissions
                .iter()
                .map(|permission| described(permission, &roles, &resources))
                .collect::<laravel::Result<Vec<_>>>()?;

            listing("permissions", &items)
        })
        .await
    }

    #[tool(description = "Show one permission.", annotations(read_only_hint = true))]
    async fn permissions_view(&self, Parameters(PermissionRef { id }): Parameters<PermissionRef>) -> CallToolResult {
        self.run(async {
            let permission = find(&id).await?;
            let role = Role::query().filter(Role::id.eq(permission.role_id)).first().await?;
            let resource = Resource::query()
                .filter(Resource::id.eq(permission.resource_id))
                .first()
                .await?;

            let roles = role.into_iter().map(|role| (role.id, role.name)).collect();
            let resources = resource
                .into_iter()
                .map(|resource| (resource.id, resource.name))
                .collect();

            Ok(json!({ "permission": described(&permission, &roles, &resources)? }))
        })
        .await
    }

    #[tool(
        description = "Grant a role permission to perform an action on a resource.",
        annotations(destructive_hint = false)
    )]
    async fn permissions_grant(&self, Parameters(input): Parameters<GrantPermission>) -> CallToolResult {
        self.run(async {
            let role = lookup::role(&input.role).await?;
            let resource = lookup::resource(&input.resource).await?;
            let permission = permissions::grant(
                &role,
                &resource,
                input.action,
                Rules {
                    fields: input.fields,
                    filters: input.filters,
                    checks: input.checks,
                    description: input.description,
                },
            )
            .await?;

            Ok(json!({ "permission": to_json(&permission)? }))
        })
        .await
    }

    #[tool(description = "Change a permission's fields, filters, checks or description.")]
    async fn permissions_update(&self, Parameters(input): Parameters<UpdatePermission>) -> CallToolResult {
        self.run(async {
            let permission = find(&input.id).await?;

            let fields = match input.fields {
                Some(fields) => fields,
                None => permission
                    .field_names()
                    .map_err(|error| laravel::Error::msg(error.to_string()))?,
            };

            let permission = permissions::update(
                permission.id,
                Rules {
                    fields,
                    filters: replaced(input.filters, permission.filters),
                    checks: replaced(input.checks, permission.checks),
                    description: input.description.or(permission.description),
                },
            )
            .await?;

            Ok(json!({ "permission": to_json(&permission)? }))
        })
        .await
    }

    #[tool(description = "Revoke a permission.", annotations(destructive_hint = true))]
    async fn permissions_revoke(&self, Parameters(PermissionRef { id }): Parameters<PermissionRef>) -> CallToolResult {
        self.run(async {
            let permission = find(&id).await?;
            permissions::revoke(permission.id).await?;

            message(format!("Revoked {} permission {}.", permission.action, permission.id))
        })
        .await
    }
}

async fn find(id: &str) -> laravel::Result<Permission> {
    let id = id
        .trim()
        .parse::<Uuid>()
        .map_err(|_| laravel::Error::msg(format!("`{id}` is not a permission id")))?;

    Permission::query().filter(Permission::id.eq(id)).first_or_fail().await
}

/// A new array replaces the old one, an empty array clears it, and no value keeps it.
fn replaced(new: Option<Value>, current: Option<Value>) -> Option<Value> {
    match new {
        Some(Value::Array(items)) if items.is_empty() => None,
        Some(value) => Some(value),
        None => current,
    }
}

fn described(
    permission: &Permission,
    roles: &HashMap<Uuid, String>,
    resources: &HashMap<Uuid, String>,
) -> laravel::Result<Value> {
    let mut value = to_json(permission)?;

    if let Some(object) = value.as_object_mut() {
        object.insert("role".into(), json!(roles.get(&permission.role_id)));
        object.insert("resource".into(), json!(resources.get(&permission.resource_id)));
    }

    Ok(value)
}
