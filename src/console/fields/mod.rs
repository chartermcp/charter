//! Console commands for managing fields.

use std::sync::Arc;

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::models::{Field, Resource};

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
pub async fn fields(#[arg(required = false)] subcommand: Option<String>, console: &mut Console) -> laravel::Result<()> {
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
        "list" => list::list_fields(console).await?,
        "create" => create::create_field(None, None, None, None, console).await?,
        "attach" => attach::attach_field(None, None, console).await?,
        "view" => view::view_field(None, console).await?,
        "update" => update::update_field(None, console).await?,
        "delete" => delete::delete_field(None, console).await?,
        _ => console.error("Invalid subcommand provided."),
    }

    Ok(())
}

fn yes_no(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

async fn pick_field_id(console: &mut Console, prompt: &str, fields: Vec<Field>) -> laravel::Result<Uuid> {
    let options = Arc::new(
        fields
            .into_iter()
            .map(|field| {
                let label = format!("{} - {}", field.name, field.id);
                (field.id, field.name, label)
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
                    Err(String::from("Select a field from the list."))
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

async fn pick_resource_id(
    console: &mut Console,
    prompt: &str,
    resources: Vec<Resource>,
) -> laravel::Result<Uuid> {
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
