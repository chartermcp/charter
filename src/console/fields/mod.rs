use laravel::console::{Choice, Console, command};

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
    match subcommand.is_none() {
        true => {
            let choice = console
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
                .await?;

            match choice {
                "list" => list::list_fields(console).await?,
                "create" => create::create_field(None, None, None, None, console).await?,
                "attach" => attach::attach_field(None, None, console).await?,
                "view" => view::view_field(None, console).await?,
                "update" => update::update_field(None, console).await?,
                "delete" => delete::delete_field(None, console).await?,
                _ => console.error("Invalid subcommand selected."),
            }
        }
        false => match subcommand.as_deref() {
            Some("list") => list::list_fields(console).await?,
            Some("create") => create::create_field(None, None, None, None, console).await?,
            Some("attach") => attach::attach_field(None, None, console).await?,
            Some("view") => view::view_field(None, console).await?,
            Some("update") => update::update_field(None, console).await?,
            Some("delete") => delete::delete_field(None, console).await?,
            _ => console.error("Invalid subcommand provided."),
        },
    }

    Ok(())
}
