use std::collections::HashSet;

use laravel::db;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::permissions::{Actions, grant_actions};
use super::{Charter, OneOrMany, listing, lookup, message, to_json};
use crate::actions::permissions::{self, Rules};
use crate::actions::roles;
use crate::models::{Resource, Role, User};
use crate::support::authz::Action;

#[derive(Deserialize, JsonSchema)]
struct RoleRef {
    /// The role id or name.
    role: String,
}

#[derive(Deserialize, JsonSchema)]
struct CreateRole {
    /// Letters, digits and underscores, starting with a letter.
    name: String,
    /// What the role is for, up to 500 characters.
    description: Option<String>,
    /// Permissions to grant on this role. Each one has the same fields as permissions_grant, without `role`.
    permissions: Option<Vec<RoleGrant>>,
    /// Users to give this role to, by id or email.
    users: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
struct RoleGrant {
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
struct UpdateRole {
    /// The role id or name.
    role: String,
    /// A new name. Keeps the current name when omitted.
    name: Option<String>,
    /// A new description. Keeps the current description when omitted; an empty string clears it.
    description: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct Membership {
    /// The role id or name.
    role: String,
    /// One user, or a list of users, by id or email.
    user: OneOrMany<String>,
}

#[tool_router(router = roles_router, vis = "pub(super)")]
impl Charter {
    #[tool(description = "List every role.", annotations(read_only_hint = true))]
    async fn roles_list(&self) -> CallToolResult {
        self.run(async { listing("roles", &Role::all_live().await?) }).await
    }

    #[tool(
        description = "Show a role with the permissions granted to it.",
        annotations(read_only_hint = true)
    )]
    async fn roles_view(&self, Parameters(RoleRef { role }): Parameters<RoleRef>) -> CallToolResult {
        self.run(async {
            let role = lookup::role(&role).await?;
            let permissions = permissions::list(Some(role.id), None)
                .await?
                .into_iter()
                .map(|listed| listed.permission)
                .collect::<Vec<_>>();

            Ok(json!({ "role": to_json(&role)?, "permissions": to_json(&permissions)? }))
        })
        .await
    }

    #[tool(
        description = "Create a role. Pass permissions to grant them and users to assign them in this call.",
        annotations(destructive_hint = false)
    )]
    async fn roles_create(&self, Parameters(input): Parameters<CreateRole>) -> CallToolResult {
        self.run(async {
            let users = match input.users {
                Some(users) => Some(lookup_users(users).await?),
                None => None,
            };
            let grants = match input.permissions {
                Some(grants) => Some(prepare_grants(grants).await?),
                None => None,
            };

            db::transaction(async move |_| {
                let role = roles::create(&input.name, input.description).await?;
                let mut value = Map::new();
                value.insert("role".into(), to_json(&role)?);

                if let Some(grants) = grants {
                    let mut created = Vec::with_capacity(grants.iter().map(|grant| grant.actions.len()).sum());

                    for grant in grants {
                        created.extend(grant_actions(&role, &grant.resource, grant.actions, grant.rules).await?);
                    }

                    value.insert("permissions".into(), to_json(&created)?);
                }

                if let Some(users) = users {
                    let mut assignments = Vec::with_capacity(users.len());

                    for user in &users {
                        let assigned = roles::assign(&role, user).await?;
                        assignments.push(json!({ "user": user.email, "assigned": assigned }));
                    }

                    value.insert("assignments".into(), json!(assignments));
                }

                Ok(Value::Object(value))
            })
            .await
        })
        .await
    }

    #[tool(description = "Rename a role or change its description.")]
    async fn roles_update(&self, Parameters(input): Parameters<UpdateRole>) -> CallToolResult {
        self.run(async {
            let role = lookup::role(&input.role).await?;
            let name = input.name.unwrap_or_else(|| role.name.clone());
            let description = input.description.or_else(|| role.description.clone());

            let role = roles::update(role.id, &name, description).await?;

            Ok(json!({ "role": to_json(&role)? }))
        })
        .await
    }

    #[tool(
        description = "Delete a role. Users lose what it granted.",
        annotations(destructive_hint = true)
    )]
    async fn roles_delete(&self, Parameters(RoleRef { role }): Parameters<RoleRef>) -> CallToolResult {
        self.run(async {
            let role = lookup::role(&role).await?;
            let deleted = roles::delete(role.id).await?;

            message(format!("Deleted role `{}`.", deleted.name))
        })
        .await
    }

    #[tool(
        description = "Give a role to a user, or to a list of users.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn roles_assign(&self, Parameters(Membership { role, user }): Parameters<Membership>) -> CallToolResult {
        self.set_membership(role, user, MembershipChange::Assign).await
    }

    #[tool(
        description = "Take a role away from a user, or from a list of users.",
        annotations(destructive_hint = true, idempotent_hint = true)
    )]
    async fn roles_revoke(&self, Parameters(Membership { role, user }): Parameters<Membership>) -> CallToolResult {
        self.set_membership(role, user, MembershipChange::Revoke).await
    }

    async fn set_membership(&self, role: String, user: OneOrMany<String>, change: MembershipChange) -> CallToolResult {
        self.run(async {
            let (many, idents) = user.into_list();
            let role = lookup::role(&role).await?;
            let users = lookup_users(idents).await?;

            if !many {
                let user = users.into_iter().next().expect("BUG: one user id parses as one user");

                return match change {
                    MembershipChange::Assign => {
                        if roles::assign(&role, &user).await? {
                            message(format!("Assigned role `{}` to {}.", role.name, user.email))
                        } else {
                            message(format!("{} already has role `{}`.", user.email, role.name))
                        }
                    }
                    MembershipChange::Revoke => {
                        if roles::revoke(&role, &user).await? {
                            message(format!("Revoked role `{}` from {}.", role.name, user.email))
                        } else {
                            message(format!("{} does not have role `{}`.", user.email, role.name))
                        }
                    }
                };
            }

            let mut rows = Vec::with_capacity(users.len());

            for user in &users {
                match change {
                    MembershipChange::Assign => {
                        let assigned = roles::assign(&role, user).await?;
                        rows.push(json!({ "user": user.email, "assigned": assigned }));
                    }
                    MembershipChange::Revoke => {
                        let revoked = roles::revoke(&role, user).await?;
                        rows.push(json!({ "user": user.email, "revoked": revoked }));
                    }
                }
            }

            let key = match change {
                MembershipChange::Assign => "assignments",
                MembershipChange::Revoke => "revocations",
            };

            Ok(json!({ key: rows }))
        })
        .await
    }
}

enum MembershipChange {
    Assign,
    Revoke,
}

struct PreparedGrant {
    resource: Resource,
    actions: Vec<Action>,
    rules: Rules,
}

async fn lookup_users(idents: Vec<String>) -> laravel::Result<Vec<User>> {
    if idents.is_empty() {
        return Err(laravel::Error::msg("provide at least one user"));
    }

    let mut users = Vec::with_capacity(idents.len());
    let mut seen = HashSet::with_capacity(idents.len());

    for ident in &idents {
        let user = lookup::user(ident).await?;

        if !seen.insert(user.id) {
            return Err(laravel::Error::msg(format!("{} is listed more than once", user.email)));
        }

        users.push(user);
    }

    Ok(users)
}

async fn prepare_grants(grants: Vec<RoleGrant>) -> laravel::Result<Vec<PreparedGrant>> {
    let mut prepared = Vec::with_capacity(grants.len());
    let mut seen = HashSet::new();

    for grant in grants {
        let resource = lookup::resource(&grant.resource).await?;
        let (_, actions) = grant.action.into_list();

        for action in &actions {
            if !seen.insert((resource.id, *action)) {
                return Err(laravel::Error::msg(format!(
                    "action `{action}` on resource `{}` is listed more than once",
                    resource.name
                )));
            }
        }

        let rules = Rules {
            fields: grant.fields,
            filters: grant.filters,
            checks: grant.checks,
            description: grant.description,
        };
        let rules = permissions::validate(&resource, rules).await?;

        prepared.push(PreparedGrant {
            resource,
            actions,
            rules,
        });
    }

    Ok(prepared)
}
