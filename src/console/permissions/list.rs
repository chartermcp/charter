use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::actions::permissions;

use crate::console::error;

/// List permissions.
#[command("permissions:list")]
pub async fn list_permissions(
    #[arg(required = false)] resource_id: Option<Uuid>,
    #[arg(required = false)] role_id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let permissions = permissions::list(role_id, resource_id).await?;

        if permissions.is_empty() {
            if crate::console::offer_to_create(console, "permission", "permissions").await? {
                error::propagate(
                    super::create::create_permission(None, None, None, None, None, None, None, json, console).await?,
                )?;
            }
            return Ok(());
        }

        console.table(
            ["Role", "Resource", "Action", "Description", "Fields", "ID"],
            permissions.into_iter().map(|listed| {
                let permission = listed.permission;
                let fields = permission.fields_label();

                [
                    listed.role,
                    listed.resource,
                    permission.action.to_string(),
                    permission.description.unwrap_or_default(),
                    fields,
                    permission.id.to_string(),
                ]
            }),
        );

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
