use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::models::Permission;

use super::pick_permission_id;

/// Revoke a permission.
#[command("permissions:delete")]
pub async fn delete_permission(
    #[arg(required = false)] id: Option<Uuid>,
    console: &mut Console,
) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let permissions = Permission::query().get().await?;

            if permissions.is_empty() {
                console.error("No permissions found.");
                return Ok(());
            }

            pick_permission_id(console, "Which permission would you like to revoke?", permissions).await?
        }
    };

    let permission = Permission::query()
        .filter(Permission::id.eq(id))
        .first_or_fail()
        .await?;

    if !console
        .confirm(format!("Revoke {} permission {}?", permission.action, permission.id))
        .default(false)
        .await?
    {
        console.line("Deletion cancelled.");
        return Ok(());
    }

    Permission::query()
        .filter(Permission::id.eq(permission.id))
        .delete()
        .await?;

    console.success("Permission revoked successfully.");

    Ok(())
}
