//! Creating roles and assigning them to users.

use laravel::model::{create, update};
use laravel::str::Uuid;

use crate::actions::resources::optional_description;
use crate::models::{Role, User, validate_role_name};
use crate::support::names;

pub async fn create(name: &str, description: Option<String>) -> laravel::Result<Role> {
    validate_role_name(name).map_err(laravel::Error::msg)?;
    let name = names::normalize_identifier(name);
    validate_role_name(&name).map_err(laravel::Error::msg)?;

    if Role::find_live_by_name(&name).await?.is_some() {
        return Err(laravel::Error::msg(format!("role `{name}` already exists")));
    }

    let description = optional_description(description)?;

    create!(Role {
        name: name,
        description: description,
        created_at: laravel::now(),
        updated_at: laravel::now(),
        deleted_at: None,
    })
    .await
}

pub async fn update(id: Uuid, name: &str, description: Option<String>) -> laravel::Result<Role> {
    let mut role = Role::find_live_or_fail(id).await?;

    validate_role_name(name).map_err(laravel::Error::msg)?;
    let name = names::normalize_identifier(name);
    validate_role_name(&name).map_err(laravel::Error::msg)?;

    if name != role.name
        && Role::find_live_by_name(&name)
            .await?
            .is_some_and(|existing| existing.id != role.id)
    {
        return Err(laravel::Error::msg(format!("role `{name}` already exists")));
    }

    let description = optional_description(description)?;

    update!(role {
        name: name,
        description: description,
        updated_at: laravel::now(),
    })
    .await?;

    Ok(role)
}

pub async fn delete(id: Uuid) -> laravel::Result<Role> {
    let mut role = Role::find_live_or_fail(id).await?;

    role.soft_delete().await?;

    Ok(role)
}

/// Returns `false` when the user already holds the role.
pub async fn assign(role: &Role, user: &User) -> laravel::Result<bool> {
    if user.has_role(&role.name).await? {
        return Ok(false);
    }

    user.assign_role(role).await?;

    Ok(true)
}

/// Returns `false` when the user does not hold the role.
pub async fn revoke(role: &Role, user: &User) -> laravel::Result<bool> {
    if !user.has_role(&role.name).await? {
        return Ok(false);
    }

    user.remove_role(role).await?;

    Ok(true)
}
