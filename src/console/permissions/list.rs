use std::collections::HashMap;

use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::models::{Permission, Resource, Role};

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
        let mut query = Permission::query();

        if let Some(resource_id) = resource_id {
            query = query.filter(Permission::resource_id.eq(resource_id));
        }

        if let Some(role_id) = role_id {
            query = query.filter(Permission::role_id.eq(role_id));
        }

        let permissions = query
            .order_by(Permission::role_id)
            .order_by(Permission::resource_id)
            .order_by(Permission::action)
            .get()
            .await?;

        if permissions.is_empty() {
            if crate::console::offer_to_create(console, "permission", "permissions").await? {
                error::propagate(
                    super::create::create_permission(None, None, None, None, None, None, None, json, console).await?,
                )?;
            }
            return Ok(());
        }

        let role_names: HashMap<Uuid, String> = Role::query()
            .get()
            .await?
            .into_iter()
            .map(|role| (role.id, role.name))
            .collect();
        let resource_names: HashMap<Uuid, String> = Resource::query()
            .get()
            .await?
            .into_iter()
            .map(|resource| (resource.id, resource.name))
            .collect();

        console.table(
            ["Role", "Resource", "Action", "Description", "Fields", "ID"],
            permissions.into_iter().map(|permission| {
                let fields = permission.fields_label();

                [
                    name_or_unknown(&role_names, permission.role_id),
                    name_or_unknown(&resource_names, permission.resource_id),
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

fn name_or_unknown(names: &HashMap<Uuid, String>, id: Uuid) -> String {
    names.get(&id).cloned().unwrap_or_else(|| String::from("?"))
}
