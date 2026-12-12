use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::{Charter, listing, lookup, message, to_json};
use crate::actions::roles;
use crate::models::Role;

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
    /// The user id or email address.
    user: String,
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
            let permissions = role.permissions().get().await?;

            Ok(json!({ "role": to_json(&role)?, "permissions": to_json(&permissions)? }))
        })
        .await
    }

    #[tool(description = "Create a role.", annotations(destructive_hint = false))]
    async fn roles_create(&self, Parameters(input): Parameters<CreateRole>) -> CallToolResult {
        self.run(async {
            let role = roles::create(&input.name, input.description).await?;

            Ok(json!({ "role": to_json(&role)? }))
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
        description = "Give a role to a user.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn roles_assign(&self, Parameters(Membership { role, user }): Parameters<Membership>) -> CallToolResult {
        self.run(async {
            let role = lookup::role(&role).await?;
            let user = lookup::user(&user).await?;

            if roles::assign(&role, &user).await? {
                message(format!("Assigned role `{}` to {}.", role.name, user.email))
            } else {
                message(format!("{} already has role `{}`.", user.email, role.name))
            }
        })
        .await
    }

    #[tool(
        description = "Take a role away from a user.",
        annotations(destructive_hint = true, idempotent_hint = true)
    )]
    async fn roles_revoke(&self, Parameters(Membership { role, user }): Parameters<Membership>) -> CallToolResult {
        self.run(async {
            let role = lookup::role(&role).await?;
            let user = lookup::user(&user).await?;

            if roles::revoke(&role, &user).await? {
                message(format!("Revoked role `{}` from {}.", role.name, user.email))
            } else {
                message(format!("{} does not have role `{}`.", user.email, role.name))
            }
        })
        .await
    }
}
