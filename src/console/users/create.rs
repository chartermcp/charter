use laravel::console::{Console, command};
use laravel::model::create;

use crate::models::{User, validate_user_name};

use super::{ask_email, ask_name, ask_password, ask_roles, email_from_argument};

/// Create a new user.
#[command("users:create")]
pub async fn create_user(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] email: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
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

    let user = create!(User {
        name: name,
        email: email,
        password: &password,
    })
    .await?;

    for role in &roles {
        user.assign_role(role).await?;
    }

    console.success(format!("User {} created successfully", user.email));

    Ok(())
}
