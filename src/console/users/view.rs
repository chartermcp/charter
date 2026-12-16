use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::models::User;

use super::pick_user_id;

use crate::console::error;

/// View a user.
#[command("users:view")]
pub async fn view_user(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => pick_user_id(console, "Which user would you like to view?").await?,
        };

        let user = User::query().filter(User::id.eq(id)).first_or_fail().await?;
        let roles = user.live_roles().await?;

        let id = user.id.to_string();

        console.table(
            ["ID", "Name", "Email", "Verified"],
            [[
                id.as_str(),
                user.name.as_str(),
                user.email.as_str(),
                if user.email_verified_at.is_some() { "yes" } else { "no" },
            ]],
        );

        if roles.is_empty() {
            console.line("No roles assigned to this user.");
        } else {
            console.table(
                ["Role", "Description", "Role ID"],
                roles
                    .into_iter()
                    .map(|role| [role.name, role.description.unwrap_or_default(), role.id.to_string()]),
            );
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
