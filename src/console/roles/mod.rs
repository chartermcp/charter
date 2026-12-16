//! Console commands for managing roles.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
use crate::models::Role;

use crate::console::error;

pub mod assign;
pub mod create;
pub mod delete;
pub mod list;
pub mod revoke;
pub mod update;
pub mod view;

/// Manage roles.
#[command("roles")]
pub async fn roles(
    #[arg(required = false)] subcommand: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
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
            "list" => error::propagate(list::list_roles(json, console).await?)?,
            "create" => error::propagate(create::create_role(None, None, json, console).await?)?,
            "view" => error::propagate(view::view_role(None, json, console).await?)?,
            "update" => error::propagate(update::update_role(None, json, console).await?)?,
            "delete" => error::propagate(delete::delete_role(None, json, console).await?)?,
            "assign" => error::propagate(assign::assign_role(None, None, json, console).await?)?,
            "revoke" => error::propagate(revoke::revoke_role(None, None, json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

pub(super) async fn pick_role_id(console: &mut Console, prompt: &str, roles: Vec<Role>) -> laravel::Result<Uuid> {
    pick(
        console,
        prompt,
        "role",
        roles.into_iter().map(|role| Entry::identified(role.id, role.name)),
    )
    .await
}

/// Roles a command can use, after offering to create the first one when none exist.
pub(super) enum RoleSource {
    /// At least one role already existed. The caller should ask which to use.
    Existing(Vec<Role>),
    /// None existed. Holds roles created from the prompt, or is empty when the user declines.
    Prompted(Vec<Role>),
}

/// Loads live roles, offering to create one when the table is empty.
///
/// Declining leaves the list empty so non-interactive runs never start a create flow.
pub(super) async fn prompt_for_missing_roles(console: &mut Console) -> laravel::Result<RoleSource> {
    let roles = Role::all_live().await?;

    if !roles.is_empty() {
        return Ok(RoleSource::Existing(roles));
    }

    if !crate::console::offer_to_create(console, "role", "roles").await? {
        return Ok(RoleSource::Prompted(Vec::new()));
    }

    match create::create_role(None, None, false, console).await? {
        0 => {}
        _ => return Ok(RoleSource::Prompted(Vec::new())),
    }

    Ok(RoleSource::Prompted(Role::all_live().await?))
}
