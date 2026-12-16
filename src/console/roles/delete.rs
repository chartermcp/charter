use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::roles;
use crate::models::Role;

use super::pick_role_id;

use crate::console::error;

/// Delete a role.
#[command("roles:delete")]
pub async fn delete_role(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => {
                let roles = Role::all_live().await?;

                if roles.is_empty() {
                    console.error("No roles found.");
                    return Ok(());
                }

                pick_role_id(console, "Which role would you like to delete?", roles).await?
            }
        };

        let role = Role::find_live_or_fail(id).await?;

        if !console
            .confirm(format!("Delete role {} - {}?", role.name, role.id))
            .default(false)
            .await?
        {
            console.line("Deletion cancelled.");
            return Ok(());
        }

        roles::delete(role.id).await?;

        console.success("Role deleted successfully.");

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
