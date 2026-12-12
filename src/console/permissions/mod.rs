//! Console commands for managing permissions.

use std::sync::Arc;

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::models::{Permission, Resource, Role};
use crate::support::authz::Action;

pub mod create;
pub mod delete;
pub mod list;
pub mod update;
pub mod view;

/// Manage permissions.
#[command("permissions")]
pub async fn permissions(
    #[arg(required = false)] subcommand: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let subcommand = match subcommand.as_deref() {
        Some(subcommand) => subcommand,
        None => {
            console
                .choice(
                    "Please select a subcommand:",
                    [
                        Choice::new("create", "Grant a permission"),
                        Choice::new("list", "List permissions"),
                        Choice::new("view", "View a permission"),
                        Choice::new("update", "Update a permission"),
                        Choice::new("delete", "Revoke a permission"),
                    ],
                )
                .await?
        }
    };

    match subcommand {
        "list" | "ls" => list::list_permissions(None, None, console).await?,
        "create" | "grant" => create::create_permission(None, None, None, None, None, None, None, console).await?,
        "view" | "show" => view::view_permission(None, console).await?,
        "update" => update::update_permission(None, console).await?,
        "delete" | "revoke" => delete::delete_permission(None, console).await?,
        _ => console.error("Invalid subcommand provided."),
    }

    Ok(())
}

async fn pick_role_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    let roles = Role::all_live().await?;

    if roles.is_empty() {
        return Err(laravel::Error::msg("No roles found."));
    }

    let options = Arc::new(
        roles
            .into_iter()
            .map(|role| {
                let label = format!("{} - {}", role.name, role.id);
                (role.id, role.name, label)
            })
            .collect::<Vec<_>>(),
    );

    let choice = console
        .ask(prompt)
        .required(true)
        .autocomplete({
            let options = Arc::clone(&options);
            move |input: &str| {
                let input = input.to_lowercase();
                options
                    .iter()
                    .filter(|(_, name, _)| name.to_lowercase().contains(&input))
                    .map(|(_, _, label)| label.clone())
                    .collect()
            }
        })
        .validate({
            let options = Arc::clone(&options);
            move |answer: &String| {
                if options.iter().any(|(_, _, label)| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a role from the list."))
                }
            }
        })
        .await?;

    Ok(options
        .iter()
        .find(|(_, _, label)| label == &choice)
        .map(|(id, _, _)| *id)
        .expect("BUG: choice was validated against options"))
}

async fn pick_resource_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    let resources = Resource::all_live().await?;

    if resources.is_empty() {
        return Err(laravel::Error::msg("No resources found."));
    }

    let options = Arc::new(
        resources
            .into_iter()
            .map(|resource| {
                let label = format!("{} - {}", resource.name, resource.id);
                (resource.id, resource.name, label)
            })
            .collect::<Vec<_>>(),
    );

    let choice = console
        .ask(prompt)
        .required(true)
        .autocomplete({
            let options = Arc::clone(&options);
            move |input: &str| {
                let input = input.to_lowercase();
                options
                    .iter()
                    .filter(|(_, name, _)| name.to_lowercase().contains(&input))
                    .map(|(_, _, label)| label.clone())
                    .collect()
            }
        })
        .validate({
            let options = Arc::clone(&options);
            move |answer: &String| {
                if options.iter().any(|(_, _, label)| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a resource from the list."))
                }
            }
        })
        .await?;

    Ok(options
        .iter()
        .find(|(_, _, label)| label == &choice)
        .map(|(id, _, _)| *id)
        .expect("BUG: choice was validated against options"))
}

async fn pick_action(console: &mut Console, current: Option<Action>) -> laravel::Result<Action> {
    let default = current.unwrap_or(Action::Read).as_str();

    let raw = console
        .ask("Action (create, read, update, delete)")
        .default(default.to_string())
        .required(true)
        .validate(|value| value.parse::<Action>().map(|_| ()))
        .await?;

    raw.parse::<Action>()
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

async fn pick_permission_id(
    console: &mut Console,
    prompt: &str,
    permissions: Vec<Permission>,
) -> laravel::Result<Uuid> {
    let options = Arc::new(
        permissions
            .into_iter()
            .map(|permission| {
                let label = format!(
                    "{} / {} / {} - {}",
                    permission.role_id, permission.resource_id, permission.action, permission.id
                );
                (permission.id, label)
            })
            .collect::<Vec<_>>(),
    );

    let choice = console
        .ask(prompt)
        .required(true)
        .autocomplete({
            let options = Arc::clone(&options);
            move |input: &str| {
                let input = input.to_lowercase();
                options
                    .iter()
                    .filter(|(_, label)| label.to_lowercase().contains(&input))
                    .map(|(_, label)| label.clone())
                    .collect()
            }
        })
        .validate({
            let options = Arc::clone(&options);
            move |answer: &String| {
                if options.iter().any(|(_, label)| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a permission from the list."))
                }
            }
        })
        .await?;

    Ok(options
        .iter()
        .find(|(_, label)| label == &choice)
        .map(|(id, _)| *id)
        .expect("BUG: choice was validated against options"))
}

fn parse_fields_csv(raw: &str) -> Result<Vec<String>, String> {
    let fields = raw
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();

    if fields.is_empty() {
        return Err(String::from("provide at least one field, or an empty JSON array `[]`"));
    }

    for field in &fields {
        crate::support::names::validate_identifier(field)?;
    }

    Ok(fields)
}

fn parse_optional_json_array(raw: &str, label: &str) -> Result<Option<serde_json::Value>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }

    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|error| format!("invalid {label} JSON: {error}"))?;

    if !value.is_array() {
        return Err(format!("{label} must be a JSON array"));
    }

    Ok(Some(value))
}
