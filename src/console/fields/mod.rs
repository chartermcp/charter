//! Console commands for managing fields.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
use crate::models::Field;

use crate::console::error;

pub mod attach;
pub mod binding;
pub mod content_type;
pub mod create;
pub mod delete;
pub mod list;
pub mod update;
pub mod view;

/// Manage fields.
#[command("fields")]
pub async fn fields(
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
                            Choice::new("create", "Create a new field"),
                            Choice::new("attach", "Attach a field to a resource"),
                            Choice::new("list", "List fields"),
                            Choice::new("view", "View a field"),
                            Choice::new("update", "Update a field"),
                            Choice::new("delete", "Delete a field"),
                        ],
                    )
                    .await?
            }
        };

        match subcommand {
            "list" => error::propagate(list::list_fields(json, console).await?)?,
            "create" => error::propagate(create::create_field(None, None, None, None, json, console).await?)?,
            "attach" => error::propagate(attach::attach_field(None, None, json, console).await?)?,
            "view" => error::propagate(view::view_field(None, json, console).await?)?,
            "update" => error::propagate(update::update_field(None, json, console).await?)?,
            "delete" => error::propagate(delete::delete_field(None, json, console).await?)?,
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

async fn pick_field_id(console: &mut Console, prompt: &str, fields: Vec<Field>) -> laravel::Result<Uuid> {
    pick(
        console,
        prompt,
        "field",
        fields.into_iter().map(|field| Entry::identified(field.id, field.name)),
    )
    .await
}
