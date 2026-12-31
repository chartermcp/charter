use laravel::console::{Console, command};

use crate::actions::resources::optional_description;
use crate::actions::roles;
use crate::models::{Role, validate_role_name};
use crate::support::names;

use crate::console::error::{self, CliError, Code};

/// Create a new role.
#[command("roles:create")]
pub async fn create_role(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] description: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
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

        let name = names::normalize_identifier(&name);
        if Role::find_live_by_name(&name).await?.is_some() {
            return Err(CliError::new(Code::DbConflict, format!("role `{name}` already exists"))
                .next_step("Choose another name, or view the existing record.")
                .into());
        }

        let description = optional_description(Some(match description {
            Some(description) => description,
            None => console.ask("Description of the role").required(false).await?,
        }))?;

        if !console.confirm(format!("Create role `{name}`?")).default(true).await? {
            return Ok(());
        }

        let role = roles::create(&name, description).await?;

        console.success(format!("Role {} created successfully", role.name));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
