//! Console commands for managing fields.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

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

async fn ask_sensitive(console: &mut Console, content_type: Option<&str>, current: bool) -> laravel::Result<bool> {
    if content_type == Some("relation") {
        return Ok(false);
    }

    Ok(console
        .confirm("Should the field be sensitive?")
        .default(current)
        .await?)
}

async fn pick_field_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    Ok(console
        .search(prompt, |query: String| async move {
            let mut fields = Field::query().filter(Field::deleted_at.is_null());

            if !query.is_empty() {
                fields = fields.filter(Field::name.contains(&query));
            }

            let fields = fields.order_by(Field::name).limit(15).get().await?;

            Ok(fields.into_iter().map(|field| Choice::new(field.id, field.name)))
        })
        .placeholder("Search by name")
        .await?)
}
