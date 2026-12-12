//! Console commands for managing roles.

use std::sync::Arc;

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::models::Role;

pub mod assign;
pub mod create;
pub mod delete;
pub mod list;
pub mod revoke;
pub mod update;
pub mod view;

/// Manage roles.
#[command("roles")]
pub async fn roles(#[arg(required = false)] subcommand: Option<String>, console: &mut Console) -> laravel::Result<()> {
    let subcommand = match subcommand.as_deref() {
        Some(subcommand) => subcommand,
        None => {
            console
                .choice(
                    "Please select a subcommand:",
                    [
                        Choice::new("create", "Create a new role"),
                        Choice::new("list", "List roles"),
                        Choice::new("view", "View a role"),
                        Choice::new("update", "Update a role"),
                        Choice::new("delete", "Delete a role"),
                        Choice::new("assign", "Assign a role to a user"),
                        Choice::new("revoke", "Revoke a role from a user"),
                    ],
                )
                .await?
        }
    };

    match subcommand {
        "list" => list::list_roles(console).await?,
        "create" => create::create_role(None, None, console).await?,
        "view" => view::view_role(None, console).await?,
        "update" => update::update_role(None, console).await?,
        "delete" => delete::delete_role(None, console).await?,
        "assign" => assign::assign_role(None, None, console).await?,
        "revoke" => revoke::revoke_role(None, None, console).await?,
        _ => console.error("Invalid subcommand provided."),
    }

    Ok(())
}

async fn pick_role_id(console: &mut Console, prompt: &str, roles: Vec<Role>) -> laravel::Result<Uuid> {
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
