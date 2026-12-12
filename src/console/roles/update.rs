use laravel::{
    console::{Console, command},
    model::update,
    str::Uuid,
};

use crate::models::{Role, validate_role_name};

use super::pick_role_id;

/// Update a role.
#[command("roles:update")]
pub async fn update_role(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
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

    let mut role = Role::find_live_or_fail(id).await?;

    let name = console
        .ask("Name of the role")
        .default(role.name.clone())
        .required(true)
        .validate(|name| validate_role_name(name))
        .await?
        .trim()
        .to_string();

    if name != role.name
        && Role::find_live_by_name(&name)
            .await?
            .is_some_and(|existing| existing.id != role.id)
    {
        return Err(laravel::Error::msg(format!("role `{name}` already exists")));
    }

    let description_raw = console
        .ask("Description of the role")
        .default(role.description.clone().unwrap_or_default())
        .required(false)
        .await?;

    if description_raw.len() > 500 {
        return Err(laravel::Error::msg("description cannot exceed 500 characters"));
    }

    let description = if description_raw.is_empty() {
        None
    } else {
        Some(description_raw)
    };

    if !console
        .confirm(format!("Update role to `{name}`?"))
        .default(true)
        .await?
    {
        return Ok(());
    }

    update!(role {
        name: name.clone(),
        description: description,
        updated_at: laravel::now(),
    })
    .await?;

    console.success(format!("Role {} updated successfully", name));

    Ok(())
}
