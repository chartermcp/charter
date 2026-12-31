use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::{Charter, listing, lookup, to_json};
use crate::actions::users::{self, UserChanges};
use crate::models::User;

#[derive(Deserialize, JsonSchema)]
struct UserRef {
    /// The user id or email address.
    user: String,
}

#[derive(Deserialize, JsonSchema)]
struct UpdateUser {
    /// The user id or email address.
    user: String,
    /// A new name. Keeps the current name when omitted.
    name: Option<String>,
    /// A new email address. Keeps the current one when omitted.
    email: Option<String>,
    /// The complete list of roles the user should hold, by id or name. Roles not listed are revoked.
    /// Keeps the current roles when omitted.
    roles: Option<Vec<String>>,
}

#[tool_router(router = users_router, vis = "pub(super)")]
impl Charter {
    #[tool(
        description = "List users with the roles they hold.",
        annotations(read_only_hint = true)
    )]
    async fn users_list(&self) -> CallToolResult {
        self.run(async {
            let users = User::query()
                .with(User::eager_live_roles())
                .order_by(User::email)
                .get()
                .await?;
            let mut items = Vec::with_capacity(users.len());

            for user in &users {
                // Serialize the bare roles: joined roles would add a `join` key...
                let roles = user.roles.iter().map(|role| &role.model).collect::<Vec<_>>();
                items.push(user_json(user, &roles)?);
            }

            listing("users", &items)
        })
        .await
    }

    #[tool(
        description = "Show a user with the roles they hold.",
        annotations(read_only_hint = true)
    )]
    async fn users_view(&self, Parameters(UserRef { user }): Parameters<UserRef>) -> CallToolResult {
        self.run(async {
            let user = lookup::user(&user).await?;

            Ok(json!({ "user": with_roles(&user).await? }))
        })
        .await
    }

    #[tool(description = "Change a user's name, email address or roles. Passwords cannot be changed here.")]
    async fn users_update(&self, Parameters(input): Parameters<UpdateUser>) -> CallToolResult {
        self.run(async {
            let user = lookup::user(&input.user).await?;

            let roles = match &input.roles {
                Some(roles) => {
                    let mut ids = Vec::with_capacity(roles.len());

                    for role in roles {
                        ids.push(lookup::role(role).await?.id);
                    }

                    Some(ids)
                }
                None => None,
            };

            let user = users::update(
                user.id,
                UserChanges {
                    name: input.name,
                    email: input.email,
                    password: None,
                    roles,
                },
            )
            .await?;

            Ok(json!({ "user": with_roles(&user).await? }))
        })
        .await
    }
}

async fn with_roles(user: &User) -> laravel::Result<serde_json::Value> {
    let roles = user.live_roles().await?;
    user_json(user, &roles)
}

fn user_json(user: &User, roles: &impl serde::Serialize) -> laravel::Result<serde_json::Value> {
    let mut value = to_json(user)?;

    if let Some(object) = value.as_object_mut() {
        object.insert("roles".into(), to_json(roles)?);
    }

    Ok(value)
}
