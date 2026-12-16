use laravel::console::{Console, command};

use crate::actions::users;
use crate::models::{User, validate_user_name};

use super::{ask_email, ask_name, ask_password, ask_roles, email_from_argument};

use crate::console::error;

/// Create a new user.
#[command("users:create")]
pub async fn create_user(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] email: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let name = match name {
            Some(name) => {
                validate_user_name(&name).map_err(laravel::Error::msg)?;
                name.trim().to_string()
            }
            None => ask_name(console, None).await?,
        };

        let email = match email {
            Some(email) => email_from_argument(&email, None).await?,
            None => ask_email(console, None, None).await?,
        };

        let password = ask_password(console).await?;
        let roles = ask_roles(console, &[]).await?;

        if !console.confirm(format!("Create user `{email}`?")).default(true).await? {
            return Ok(());
        }

        User::ensure_email_available(&email, None).await?;

        let user = users::create(&name, &email, &password, &roles).await?;

        console.success(format!("User {} created successfully", user.email));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
