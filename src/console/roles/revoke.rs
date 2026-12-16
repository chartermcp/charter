use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::actions::roles;
use crate::models::{Role, User};

use crate::console::users::pick_user_id;

use super::pick_role_id;

use crate::console::error;

/// Revoke a role from a user.
#[command("roles:revoke")]
pub async fn revoke_role(
    #[arg(required = false)] role_id: Option<Uuid>,
    #[arg(required = false)] user_id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let role_id = match role_id {
            Some(role_id) => role_id,
            None => {
                let roles = Role::all_live().await?;

                if roles.is_empty() {
                    console.error("No roles found.");
                    return Ok(());
                }

                pick_role_id(console, "Which role would you like to revoke?", roles).await?
            }
        };

        let role = Role::find_live_or_fail(role_id).await?;

        let user_id = match user_id {
            Some(user_id) => user_id,
            None => pick_user_id(console, "Which user should lose this role?").await?,
        };

        let user = User::query().filter(User::id.eq(user_id)).first_or_fail().await?;

        if !user.has_role(&role.name).await? {
            console.line(format!("User {} does not have role `{}`.", user.email, role.name));
            return Ok(());
        }

        if !console
            .confirm(format!(
                "Revoke role `{}` from user {} ({})?",
                role.name, user.email, user.id
            ))
            .default(false)
            .await?
        {
            return Ok(());
        }

        roles::revoke(&role, &user).await?;

        console.success(format!("Revoked role `{}` from user {}.", role.name, user.email));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
