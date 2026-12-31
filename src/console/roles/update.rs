use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::resources::optional_description;
use crate::actions::roles;
use crate::models::{Role, validate_role_name};
use crate::support::names;

use super::pick_role_id;

use crate::console::error::{self, CliError, Code};

/// Update a role.
#[command("roles:update")]
pub async fn update_role(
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

                pick_role_id(console, "Which role would you like to update?", roles).await?
            }
        };

        let role = Role::find_live_or_fail(id).await?;

        let name = console
            .ask("Name of the role")
            .default(role.name.clone())
            .required(true)
            .validate(|name| validate_role_name(name))
            .await?
            .trim()
            .to_string();

        let name = names::normalize_identifier(&name);
        if name != role.name
            && Role::find_live_by_name(&name)
                .await?
                .is_some_and(|existing| existing.id != role.id)
        {
            return Err(CliError::new(Code::DbConflict, format!("role `{name}` already exists"))
                .next_step("Choose another name, or view the existing record.")
                .into());
        }

        let description = optional_description(Some(
            console
                .ask("Description of the role")
                .default(role.description.clone().unwrap_or_default())
                .required(false)
                .await?,
        ))?;

        if !console
            .confirm(format!("Update role to `{name}`?"))
            .default(true)
            .await?
        {
            return Ok(());
        }

        roles::update(role.id, &name, description).await?;

        console.success(format!("Role {name} updated successfully"));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
