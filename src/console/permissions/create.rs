use laravel::console::{Console, command};
use laravel::str::Uuid;
use serde_json::Value;

use crate::models::{Permission, Resource, Role};
use crate::support::authz::Action;

use super::{parse_fields_csv, parse_optional_json_array, pick_action, pick_resource_id, pick_role_id};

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
    console: &mut Console,
) -> laravel::Result<()> {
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
        return Err(laravel::Error::msg(format!(
            "permission already exists for role `{}`, resource `{}`, action `{}`",
            role.name, resource.name, action
        )));
    }

    let field_names = match fields {
        Some(fields) => {
            if fields.trim() == "[]" {
                Vec::new()
            } else {
                parse_fields_csv(&fields).map_err(laravel::Error::msg)?
            }
        }
        None => {
            let raw = console
                .ask("Fields (comma-separated, or [] for none)")
                .required(true)
                .await?;
            if raw.trim() == "[]" {
                Vec::new()
            } else {
                parse_fields_csv(&raw).map_err(laravel::Error::msg)?
            }
        }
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

    let fields_display = fields_json.to_string();
    let filters_display = filters.as_ref().map(|value| value.to_string()).unwrap_or_default();
    let checks_display = checks.as_ref().map(|value| value.to_string()).unwrap_or_default();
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

    let permission = role
        .give_permission_to(&resource, action, field_names, filters, checks, description)
        .await?;

    console.success(format!(
        "Granted {} on {} to role {} ({})",
        action, resource.name, role.name, permission.id
    ));

    Ok(())
}

fn optional_description(raw: Option<String>) -> laravel::Result<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    if raw.len() > 500 {
        return Err(laravel::Error::msg("description cannot exceed 500 characters"));
    }

    if raw.is_empty() { Ok(None) } else { Ok(Some(raw)) }
}
