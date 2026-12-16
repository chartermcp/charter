use laravel::console::{Console, command};

use crate::models::User;

use crate::console::error;

/// List users.
#[command("users:list")]
pub async fn list_users(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let users = User::query().order_by(User::email).get().await?;

        if users.is_empty() {
            if crate::console::offer_to_create(console, "user", "users").await? {
                error::propagate(super::create::create_user(None, None, json, console).await?)?;
            }
            return Ok(());
        }

        let mut rows = Vec::with_capacity(users.len());

        for user in users {
            let roles = user
                .live_roles()
                .await?
                .into_iter()
                .map(|role| role.name)
                .collect::<Vec<_>>()
                .join(", ");

            rows.push([
                user.id.to_string(),
                user.name,
                user.email,
                if user.email_verified_at.is_some() { "yes" } else { "no" }.to_string(),
                roles,
            ]);
        }

        console.table(["ID", "Name", "Email", "Verified", "Roles"], rows);

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
