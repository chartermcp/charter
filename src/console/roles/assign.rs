use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::actions::roles;
use crate::models::{Role, User};

use crate::console::users::pick_user_id;

use super::pick_role_id;

use crate::console::error;

/// Assign a role to a user.
#[command("roles:assign")]
pub async fn assign_role(
    #[arg(required = false)] role_id: Option<Uuid>,
    #[arg(required = false)] user_id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let role_id = match role_id {
            Some(role_id) => role_id,
            None => match super::prompt_for_missing_roles(console).await? {
                super::RoleSource::Existing(roles) => {
                    pick_role_id(console, "Which role would you like to assign?", roles).await?
                }
                super::RoleSource::Prompted(roles) => {
                    let Some(role) = roles.into_iter().next() else {
                        return Ok(());
                    };

                    role.id
                }
            },
        };

        let role = Role::find_live_or_fail(role_id).await?;

        let user_id = match user_id {
            Some(user_id) => user_id,
            None => pick_user_id(console, "Which user should receive this role?").await?,
        };

        let user = User::query().filter(User::id.eq(user_id)).first_or_fail().await?;

        if user.has_role(&role.name).await? {
            console.line(format!("User {} already has role `{}`.", user.email, role.name));
            return Ok(());
        }

        if !console
            .confirm(format!(
                "Assign role `{}` to user {} ({})?",
                role.name, user.email, user.id
            ))
            .default(true)
            .await?
        {
            return Ok(());
        }

        roles::assign(&role, &user).await?;

        console.success(format!("Assigned role `{}` to user {}.", role.name, user.email));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
