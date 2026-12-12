use laravel::console::{Console, command};
use laravel::model::create;

use crate::models::{Role, validate_role_name};

/// Create a new role.
#[command("roles:create")]
pub async fn create_role(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] description: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let name = match name {
        Some(name) => {
            validate_role_name(&name).map_err(laravel::Error::msg)?;
            name.trim().to_string()
        }
        None => console
            .ask("Name of the role")
            .required(true)
            .validate(|name| validate_role_name(name))
            .await?
            .trim()
            .to_string(),
    };

    if Role::find_live_by_name(&name).await?.is_some() {
        return Err(laravel::Error::msg(format!("role `{name}` already exists")));
    }

    let description = optional_description(description, console).await?;

    if !console.confirm(format!("Create role `{name}`?")).default(true).await? {
        return Ok(());
    }

    let role = create!(Role {
        name: name.clone(),
        description: description,
        created_at: laravel::now(),
        updated_at: laravel::now(),
        deleted_at: None,
    })
    .await?;

    console.success(format!("Role {} created successfully", role.name));

    Ok(())
}

async fn optional_description(description: Option<String>, console: &mut Console) -> laravel::Result<Option<String>> {
    let raw = match description {
        Some(description) => description,
        None => console.ask("Description of the role").required(false).await?,
    };

    if raw.len() > 500 {
        return Err(laravel::Error::msg("description cannot exceed 500 characters"));
    }

    if raw.is_empty() { Ok(None) } else { Ok(Some(raw)) }
}
