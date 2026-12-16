//! Console commands for managing resources.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
use crate::models::Resource;

use crate::console::error;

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
            "list" => error::propagate(list::list_resources(json, console).await?)?,
            "create" => error::propagate(create::create_resource(None, None, None, None, None, json, console).await?)?,
            "delete" => error::propagate(delete::delete_resource(None, json, console).await?)?,
            "disable" => error::propagate(disable::disable_resource(None, json, console).await?)?,
            "enable" => error::propagate(enable::enable_resource(None, json, console).await?)?,
            "view" => error::propagate(view::view_resource(None, json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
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
