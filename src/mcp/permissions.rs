use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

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
    /// One action, or a list of actions that share these fields, filters and checks.
    action: Actions,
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
        description = "Grant a role one action on a resource, or a list of actions that share the same fields, filters and checks.",
        annotations(destructive_hint = false)
    )]
    async fn permissions_grant(&self, Parameters(input): Parameters<GrantPermission>) -> CallToolResult {
        self.run(async {
            let (many, actions) = input.action.into_list();
            let role = lookup::role(&input.role).await?;
            let resource = lookup::resource(&input.resource).await?;
            let rules = Rules {
                fields: input.fields,
                filters: input.filters,
                checks: input.checks,
                description: input.description,
            };

            let fields = Value::Array(rules.fields.iter().cloned().map(Value::String).collect());
            Permission::validate_payload(&fields, rules.filters.as_ref(), rules.checks.as_ref())
                .map_err(|error| laravel::Error::msg(error.to_string()))?;

            for action in &actions {
                if Permission::find_for(role.id, resource.id, *action).await?.is_some() {
                    return Err(laravel::Error::msg(format!(
                        "permission already exists for role `{}`, resource `{}`, action `{action}`",
                        role.name, resource.name
                    )));
                }
            }

            let created = grant_actions(&role, &resource, actions, rules).await?;

            if many {
                Ok(json!({ "permissions": to_json(&created)? }))
            } else {
                let permission = created
                    .into_iter()
                    .next()
                    .expect("BUG: a single action parses as one permission");

                Ok(json!({ "permission": to_json(&permission)? }))
            }
        })
        .await
    }

    #[tool(description = "Change a permission's fields, filters, checks or description.")]
    async fn permissions_update(&self, Parameters(input): Parameters<UpdatePermission>) -> CallToolResult {
        self.run(Box::pin(async {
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
        }))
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

/// One action, or a list of them. Parsed from the action name so an unknown name stays in the error.
///
/// Empty lists and repeated actions are refused here, so a value of this type is grantable.
pub(crate) struct Actions {
    many: bool,
    actions: Vec<Action>,
}

impl Actions {
    pub(crate) fn into_list(self) -> (bool, Vec<Action>) {
        (self.many, self.actions)
    }
}

impl<'de> Deserialize<'de> for Actions {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;

        match value {
            Value::String(raw) => Ok(Self {
                many: false,
                actions: vec![parse_action(&raw).map_err(serde::de::Error::custom)?],
            }),
            Value::Array(items) => {
                let mut actions = Vec::with_capacity(items.len());
                let mut seen = HashSet::with_capacity(items.len());

                for item in items {
                    let Some(raw) = item.as_str() else {
                        return Err(serde::de::Error::custom("each action must be a string"));
                    };

                    let action = parse_action(raw).map_err(serde::de::Error::custom)?;

                    if !seen.insert(action) {
                        return Err(serde::de::Error::custom(format!(
                            "action `{action}` is listed more than once"
                        )));
                    }

                    actions.push(action);
                }

                if actions.is_empty() {
                    return Err(serde::de::Error::custom("provide at least one action"));
                }

                Ok(Self { many: true, actions })
            }
            _ => Err(serde::de::Error::custom("action must be a string or a list of strings")),
        }
    }
}

impl JsonSchema for Actions {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Actions")
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let action = generator.subschema_for::<Action>().to_value();
        let listed = json!({
            "type": "array",
            "items": &action,
        });
        let schema = json!({ "oneOf": [action, listed] });

        schema.try_into().expect("BUG: action schema is an object")
    }
}

fn parse_action(raw: &str) -> Result<Action, crate::support::authz::AuthzError> {
    Action::from_str(raw)
}

/// Grant every action with the same rules. `actions` is never empty.
pub(crate) async fn grant_actions(
    role: &Role,
    resource: &Resource,
    actions: Vec<Action>,
    rules: Rules,
) -> laravel::Result<Vec<Permission>> {
    let mut actions = actions.into_iter();
    let last = actions
        .next_back()
        .expect("BUG: actions come from a parsed Actions value, which is never empty");
    let mut created = Vec::with_capacity(actions.len() + 1);

    for action in actions {
        created.push(permissions::grant(role, resource, action, rules.clone()).await?);
    }

    created.push(permissions::grant(role, resource, last, rules).await?);

    Ok(created)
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
