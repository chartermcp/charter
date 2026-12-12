use laravel::console::{Console, command};
use laravel::model::update;
use laravel::str::Uuid;

use crate::models::User;

use super::{ask_email, ask_name, ask_password, ask_roles, pick_user_id};

/// Update a user's details and roles.
#[command("users:update")]
pub async fn update_user(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => pick_user_id(console, "Which user would you like to update?").await?,
    };

    let mut user = User::query().filter(User::id.eq(id)).first_or_fail().await?;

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

    if email != user.email {
        User::ensure_email_available(&email, Some(user.id)).await?;
    }

    if name != user.name || email != user.email {
        update!(user {
            name: &name,
            email: &email,
            updated_at: laravel::now(),
        })
        .await?;
    }

    if let Some(password) = password {
        update!(user {
            password: &password,
            updated_at: laravel::now(),
        })
        .await?;
    }

    let wanted = roles.iter().map(|role| role.id).collect::<Vec<_>>();

    for role in user.live_roles().await? {
        if !wanted.contains(&role.id) {
            user.remove_role(&role).await?;
        }
    }

    for role in &roles {
        if !current_roles.contains(&role.id) {
            user.assign_role(role).await?;
        }
    }

    console.success(format!("User {email} updated successfully"));

    Ok(())
}
