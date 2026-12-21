use laravel::console::{Console, command};

use crate::actions::resources::{self, NewResource};
use crate::console::error::{self, CliError, Code};
use crate::support::names;

use super::yes_no;

/// Create a new resource.
#[command("resources:create")]
pub async fn create_resource(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] enabled: Option<bool>,
    #[arg(required = false)] description: Option<String>,
    #[arg(required = false)] read_only: Option<bool>,
    #[arg(required = false)] allow_anonymous_access: Option<bool>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let name = match name {
            Some(name) => {
                resources::validate_name(&name).await.map_err(laravel::Error::msg)?;
                name
            }
            None => {
                console
                    .ask("Name of the resource")
                    .required(true)
                    .validate(|name| names::validate_resource_name(name))
                    .await?
            }
        };

        let stored_name = names::normalize_identifier(&name);
        if resources::name_is_taken(&stored_name).await? {
            return Err(CliError::new(
                Code::DbConflict,
                format!("a resource named `{stored_name}` already exists"),
            )
            .next_step("Choose another name, or view the existing record.")
            .into());
        }

        let enabled = match enabled {
            Some(enabled) => enabled,
            None => console.confirm("Should the resource be enabled?").default(true).await?,
        };

        let description = resources::optional_description(match description {
            Some(description) => Some(description),
            None => Some(console.ask("Description of the resource").required(false).await?),
        })?;

        let read_only = match read_only {
            Some(read_only) => read_only,
            None => {
                console
                    .confirm("Should the resource be read-only?")
                    .default(false)
                    .await?
            }
        };

        let allow_anonymous_access = match allow_anonymous_access {
            Some(allow_anonymous_access) => allow_anonymous_access,
            None => {
                console
                    .confirm("Should the resource allow anonymous access?")
                    .default(false)
                    .await?
            }
        };

        console.note("Review", "Please review the resource details before creating it.");

        console.table(
            ["Name", "Enabled", "Description", "Read Only", "Allow Anonymous Access"],
            [[
                name.as_str(),
                yes_no(enabled),
                description.as_deref().unwrap_or(""),
                yes_no(read_only),
                yes_no(allow_anonymous_access),
            ]],
        );

        if !console.confirm("Should the resource be created?").default(true).await? {
            return Ok(());
        }

        let resource = resources::create(NewResource {
            name,
            enabled,
            description,
            read_only,
            allow_anonymous_access,
        })
        .await?;

        console.success(format!("Resource {} created successfully", resource.name));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
