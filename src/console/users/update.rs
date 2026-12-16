use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::actions::users::{self, UserChanges};
use crate::models::User;

use super::{ask_email, ask_name, ask_password, ask_roles, pick_user_id};

use crate::console::error;

/// Update a user's details and roles.
#[command("users:update")]
pub async fn update_user(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => pick_user_id(console, "Which user would you like to update?").await?,
        };

        let user = User::query().filter(User::id.eq(id)).first_or_fail().await?;

        let name = ask_name(console, Some(&user.name)).await?;
        let email = ask_email(console, Some(&user.email), Some(user.id)).await?;

        let password = if console.confirm("Change the password?").default(false).await? {
            Some(ask_password(console).await?)
        } else {
            None
        };

        let current_roles = user
            .live_roles()
            .await?
            .into_iter()
            .map(|role| role.id)
            .collect::<Vec<_>>();
        let roles = ask_roles(console, &current_roles).await?;

        if !console.confirm(format!("Update user `{email}`?")).default(true).await? {
            return Ok(());
        }

        users::update(
            user.id,
            UserChanges {
                name: Some(name),
                email: Some(email.clone()),
                password,
                roles: Some(roles.iter().map(|role| role.id).collect()),
            },
        )
        .await?;

        console.success(format!("User {email} updated successfully"));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
