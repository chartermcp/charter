use std::borrow::Cow;

use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::models::{Permission, Resource, Role};

use super::pick_permission_id;

/// View a permission.
#[command("permissions:view")]
pub async fn view_permission(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let permissions = Permission::query().get().await?;

            if permissions.is_empty() {
                console.error("No permissions found.");
                return Ok(());
            }

            pick_permission_id(console, "Which permission would you like to view?", permissions).await?
        }
    };

    let permission = Permission::query()
        .filter(Permission::id.eq(id))
        .first_or_fail()
        .await?;

    let role = Role::query().filter(Role::id.eq(permission.role_id)).first().await?;
    let resource = Resource::query()
        .filter(Resource::id.eq(permission.resource_id))
        .first()
        .await?;

    console.table(
        [
            "Role",
            "Resource",
            "Action",
            "Description",
            "Fields",
            "Filters",
            "Checks",
            "ID",
        ],
        [[
            Cow::Borrowed(role.as_ref().map(|role| role.name.as_str()).unwrap_or("?")),
            Cow::Borrowed(resource.as_ref().map(|resource| resource.name.as_str()).unwrap_or("?")),
            Cow::Borrowed(permission.action.as_str()),
            Cow::Borrowed(permission.description.as_deref().unwrap_or("")),
            Cow::Owned(permission.fields_label()),
            Cow::Owned(
                permission
                    .filters
                    .as_ref()
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            ),
            Cow::Owned(
                permission
                    .checks
                    .as_ref()
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            ),
            Cow::Owned(permission.id.to_string()),
        ]],
    );

    Ok(())
}
