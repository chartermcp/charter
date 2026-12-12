//! Console commands for managing resources.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
use crate::models::Resource;

pub mod create;
pub mod delete;
pub mod disable;
pub mod enable;
pub mod list;
pub mod view;

/// Create a default command that will parse subcommands and show help if no subcommand is provided.
#[command("resources")]
pub async fn resources(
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
                        Choice::new("create", "Create a new resource"),
                        Choice::new("list", "List resources"),
                        Choice::new("disable", "Disable a resource"),
                        Choice::new("enable", "Enable a resource"),
                        Choice::new("view", "View a resource"),
                        Choice::new("delete", "Delete a resource"),
                    ],
                )
                .await?
        }
    };

    match subcommand {
        "list" => list::list_resources(console).await?,
        "create" => create::create_resource(None, None, None, None, None, console).await?,
        "delete" => delete::delete_resource(None, console).await?,
        "disable" => disable::disable_resource(None, console).await?,
        "enable" => enable::enable_resource(None, console).await?,
        "view" => view::view_resource(None, console).await?,
        _ => console.error("Invalid subcommand provided."),
    }

    Ok(())
}

fn yes_no(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

pub(super) async fn pick_resource_id(
    console: &mut Console,
    prompt: &str,
    resources: Vec<Resource>,
) -> laravel::Result<Uuid> {
    pick(
        console,
        prompt,
        "resource",
        resources
            .into_iter()
            .map(|resource| Entry::identified(resource.id, resource.name)),
    )
    .await
}
