use laravel::console::{Choice, Console, command};

pub mod create;
pub mod delete;
pub mod disable;
pub mod enable;
pub mod list;
pub mod view;

// create a default command that will parse subcommands and show help if no subcommand is provided
#[command("resources")]
pub async fn resources(
    #[arg(required = false)] subcommand: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    match subcommand.is_none() {
        true => {
            let choice = console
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
                .await?;

            match choice {
                "list" => list::list_resources(console).await?,
                "help" => console.line("Help information for resources command."),
                "create" => create::create_resource(None, None, None, None, None, console).await?,
                "delete" => delete::delete_resource(None, console).await?,
                "disable" => disable::disable_resource(None, console).await?,
                "enable" => enable::enable_resource(None, console).await?,
                "view" => view::view_resource(None, console).await?,
                _ => console.error("Invalid subcommand selected."),
            }
        }
        false => match subcommand.as_deref() {
            Some("list") => list::list_resources(console).await?,
            Some("create") => create::create_resource(None, None, None, None, None, console).await?,
            Some("delete") => delete::delete_resource(None, console).await?,
            Some("disable") => disable::disable_resource(None, console).await?,
            Some("enable") => enable::enable_resource(None, console).await?,
            Some("view") => view::view_resource(None, console).await?,
            _ => console.error("Invalid subcommand provided."),
        },
    }

    Ok(())
}
