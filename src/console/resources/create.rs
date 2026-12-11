use laravel::{
    console::{Console, command},
    model::create,
};

use crate::support::names;
use crate::{events::ResourceCreated, models::Resource};

pub struct CreatedResourceInput {
    pub name: String,
    pub enabled: bool,
    pub description: Option<String>,
    pub read_only: bool,
    pub allow_anonymous_access: bool,
}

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

    let description = match description {
        Some(description) => description,
        None => console.ask("Description of the resource").required(false).await?,
    };

    if description.len() > 500 {
        return Err(laravel::Error::msg("Description cannot exceed 500 characters"));
    }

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

    let input = CreatedResourceInput {
        name: name.clone(),
        enabled,
        description: if description.is_empty() {
            None
        } else {
            Some(description.clone())
        },
        read_only,
        allow_anonymous_access,
    };

    console.note("Review", "Please review the resource details before creating it.");

    console.table(
        ["Name", "Enabled", "Description", "Read Only", "Allow Anonymous Access"],
        [[
            input.name,
            if input.enabled {
                "Yes".to_string()
            } else {
                "No".to_string()
            },
            input.description.unwrap_or_default(),
            if input.read_only {
                "Yes".to_string()
            } else {
                "No".to_string()
            },
            if input.allow_anonymous_access {
                "Yes".to_string()
            } else {
                "No".to_string()
            },
        ]],
    );

    if !console.confirm("Should the resource be created?").default(true).await? {
        return Ok(());
    }

    // create the resource in the database
    let resource = create!(Resource {
        name: name.clone(),
        enabled: enabled,
        description: description,
        read_only: read_only,
        allow_anonymous_access: allow_anonymous_access,
    })
    .await?;

    console.success(format!("Resource {name} created successfully"));

    ResourceCreated { resource }.dispatch().await?;

    Ok(())
}
