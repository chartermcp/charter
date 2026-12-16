use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::permissions::{self, Rules};
use crate::actions::resources::optional_description;
use crate::models::{Permission, Resource};

use super::{ask_fields, parse_optional_json_array, pick_permission_id};

use crate::console::error;

/// Update a permission's fields, filters, or checks.
#[command("permissions:update")]
pub async fn update_permission(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => {
                let permissions = Permission::query().get().await?;

                if permissions.is_empty() {
                    console.error("No permissions found.");
                    return Ok(());
                }

                pick_permission_id(console, "Which permission would you like to update?", permissions).await?
            }
        };

        let permission = Permission::query()
            .filter(Permission::id.eq(id))
            .first_or_fail()
            .await?;

        let resource = Resource::find_live_or_fail(permission.resource_id).await?;
        let field_names = ask_fields(console, &resource, &permission.field_names().unwrap_or_default()).await?;

        let filters_default = permission
            .filters
            .as_ref()
            .map_or_default(std::string::ToString::to_string);
        let filters_raw = console
            .ask("Filters JSON array (leave blank to clear)")
            .default(filters_default)
            .required(false)
            .await?;
        let filters = parse_optional_json_array(&filters_raw, "filters").map_err(laravel::Error::msg)?;

        let checks_default = permission
            .checks
            .as_ref()
            .map_or_default(std::string::ToString::to_string);
        let checks_raw = console
            .ask("Checks JSON array (leave blank to clear)")
            .default(checks_default)
            .required(false)
            .await?;
        let checks = parse_optional_json_array(&checks_raw, "checks").map_err(laravel::Error::msg)?;

        let description_raw = console
            .ask("Description of the permission")
            .default(permission.description.clone().unwrap_or_default())
            .required(false)
            .await?;

        let description = optional_description(Some(description_raw))?;

        if !console.confirm("Update this permission?").default(true).await? {
            return Ok(());
        }

        permissions::update(
            permission.id,
            Rules {
                fields: field_names,
                filters,
                checks,
                description,
            },
        )
        .await?;

        console.success(format!("Permission {} updated successfully", permission.id));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
