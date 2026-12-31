use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::permissions;
use crate::models::Role;

use super::pick_role_id;

use crate::console::error;

/// View a role.
#[command("roles:view")]
pub async fn view_role(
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

                pick_role_id(console, "Which role would you like to view?", roles).await?
            }
        };

        let role = Role::find_live_or_fail(id).await?;
        let permissions = permissions::list(Some(role.id), None).await?;

        let role_id = role.id.to_string();
        console.table(
            ["Name", "Description", "ID"],
            [[
                role.name.as_str(),
                role.description.as_deref().unwrap_or(""),
                role_id.as_str(),
            ]],
        );

        if permissions.is_empty() {
            console.line("No permissions granted to this role.");
        } else {
            console.table(
                ["Action", "Resource ID", "Description", "Fields", "Permission ID"],
                permissions.into_iter().map(|listed| {
                    let permission = listed.permission;
                    let fields = permission.fields_label();

                    [
                        permission.action.to_string(),
                        permission.resource_id.to_string(),
                        permission.description.unwrap_or_default(),
                        fields,
                        permission.id.to_string(),
                    ]
                }),
            );
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
