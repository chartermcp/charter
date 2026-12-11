use laravel::{
    console::{Console, command},
    model::create,
};

use crate::support::names;
use crate::{events::ResourceCreated, models::Resource};

use super::yes_no;

/// Create a new resource.
#[command("resources:create")]
pub async fn create_resource(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] enabled: Option<bool>,
    #[arg(required = false)] description: Option<String>,
    #[arg(required = false)] read_only: Option<bool>,
    #[arg(required = false)] allow_anonymous_access: Option<bool>,
    console: &mut Console,
) -> laravel::Result<()> {
    let name = match name {
        Some(name) => {
            names::validate_identifier(&name).map_err(laravel::Error::msg)?;
            name
        }
        None => {
            console
                .ask("Name of the resource")
                .required(true)
                .validate(|name| names::validate_identifier(name))
                .await?
        }
    };

    let enabled = match enabled {
        Some(enabled) => enabled,
        None => console.confirm("Should the resource be enabled?").default(true).await?,
    };

    let description = {
        let raw = match description {
            Some(description) => description,
            None => console.ask("Description of the resource").required(false).await?,
        };
        if raw.len() > 500 {
            return Err(laravel::Error::msg("description cannot exceed 500 characters"));
        }
        if raw.is_empty() {
            None
        } else {
            Some(raw)
        }
    };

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

    let resource = create!(Resource {
        name,
        enabled,
        description,
        read_only,
        allow_anonymous_access,
    })
    .await?;

    console.success(format!("Resource {} created successfully", resource.name));

    ResourceCreated { resource }.dispatch().await?;

    Ok(())
}
