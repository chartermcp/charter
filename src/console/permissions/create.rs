use laravel::console::{Console, command};
use laravel::str::Uuid;
use serde_json::Value;

use crate::actions::permissions::{self, Rules};
use crate::models::{Permission, Resource, Role};
use crate::support::authz::{self, Action};

use crate::actions::resources::optional_description;

use super::{ask_fields, parse_fields_csv, parse_optional_json_array, pick_action, pick_resource_id, pick_role_id};

use crate::console::error::{self, CliError, Code};

/// Grant a permission to a role for a resource action.
#[command("permissions:create")]
pub async fn create_permission(
    #[arg(required = false)] role_id: Option<Uuid>,
    #[arg(required = false)] resource_id: Option<Uuid>,
    #[arg(required = false)] action: Option<String>,
    #[arg(required = false)] fields: Option<String>,
    #[arg(required = false)] filters: Option<String>,
    #[arg(required = false)] checks: Option<String>,
    #[arg(required = false)] description: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let role_id = match role_id {
            Some(role_id) => role_id,
            None => pick_role_id(console, "Which role should receive this permission?").await?,
        };
        let role = Role::find_live_or_fail(role_id).await?;

        let resource_id = match resource_id {
            Some(resource_id) => resource_id,
            None => pick_resource_id(console, "Which resource does this permission apply to?").await?,
        };
        let resource = Resource::find_live_or_fail(resource_id).await?;

        let action = match action {
            Some(action) => action
                .parse::<Action>()
                .map_err(|error| laravel::Error::msg(error.to_string()))?,
            None => pick_action(console, None).await?,
        };

        if Permission::find_for(role.id, resource.id, action).await?.is_some() {
            return Err(CliError::new(
                Code::DbConflict,
                format!(
                    "permission already exists for role `{}`, resource `{}`, action `{}`",
                    role.name, resource.name, action
                ),
            )
            .next_step("Choose another name, or view the existing record.")
            .into());
        }

        let field_names = match fields {
            Some(fields) => parse_fields_csv(&fields).map_err(laravel::Error::msg)?,
            None => ask_fields(console, &resource, &[]).await?,
        };

        let filters = match filters {
            Some(filters) => parse_optional_json_array(&filters, "filters").map_err(laravel::Error::msg)?,
            None => {
                let raw = console
                    .ask("Filters JSON array (leave blank for none)")
                    .required(false)
                    .await?;
                parse_optional_json_array(&raw, "filters").map_err(laravel::Error::msg)?
            }
        };

        let checks = match checks {
            Some(checks) => parse_optional_json_array(&checks, "checks").map_err(laravel::Error::msg)?,
            None => {
                let raw = console
                    .ask("Checks JSON array (leave blank for none)")
                    .required(false)
                    .await?;
                parse_optional_json_array(&raw, "checks").map_err(laravel::Error::msg)?
            }
        };

        let description = match description {
            Some(description) => optional_description(Some(description))?,
            None => {
                let raw = console.ask("Description of the permission").required(false).await?;
                optional_description(Some(raw))?
            }
        };

        let fields_json = Value::Array(field_names.iter().cloned().map(Value::String).collect());
        Permission::validate_payload(&fields_json, filters.as_ref(), checks.as_ref())
            .map_err(|error| laravel::Error::msg(error.to_string()))?;

        let fields_display = if authz::grants_all_fields(&field_names) {
            String::from("all")
        } else {
            fields_json.to_string()
        };
        let filters_display = filters.as_ref().map_or_default(std::string::ToString::to_string);
        let checks_display = checks.as_ref().map_or_default(std::string::ToString::to_string);
        let description_display = description.as_deref().unwrap_or("");

        console.table(
            [
                "Role",
                "Resource",
                "Action",
                "Fields",
                "Filters",
                "Checks",
                "Description",
            ],
            [[
                role.name.as_str(),
                resource.name.as_str(),
                action.as_str(),
                fields_display.as_str(),
                filters_display.as_str(),
                checks_display.as_str(),
                description_display,
            ]],
        );

        if !console.confirm("Grant this permission?").default(true).await? {
            return Ok(());
        }

        let permission = permissions::grant(
            &role,
            &resource,
            action,
            Rules {
                fields: field_names,
                filters,
                checks,
                description,
            },
        )
        .await?;

        console.success(format!(
            "Granted {} on {} to role {} ({})",
            action, resource.name, role.name, permission.id
        ));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
