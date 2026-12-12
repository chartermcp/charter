use std::sync::Arc;

use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::models::{Role, User};

use super::pick_role_id;

/// Revoke a role from a user.
#[command("roles:revoke")]
pub async fn revoke_role(
    #[arg(required = false)] role_id: Option<Uuid>,
    #[arg(required = false)] user_id: Option<u64>,
    console: &mut Console,
) -> laravel::Result<()> {
    let role_id = match role_id {
        Some(role_id) => role_id,
        None => {
            let roles = Role::all_live().await?;

            if roles.is_empty() {
                console.error("No roles found.");
                return Ok(());
            }

            pick_role_id(console, "Which role would you like to revoke?", roles).await?
        }
    };

    let role = Role::find_live_or_fail(role_id).await?;

    let user_id = match user_id {
        Some(user_id) => user_id,
        None => pick_user_id(console, "Which user should lose this role?").await?,
    };

    let user = User::query().filter(User::id.eq(user_id)).first_or_fail().await?;

    if !user.has_role(&role.name).await? {
        console.line(format!("User {} does not have role `{}`.", user.email, role.name));
        return Ok(());
    }

    if !console
        .confirm(format!(
            "Revoke role `{}` from user {} ({})?",
            role.name, user.email, user.id
        ))
        .default(false)
        .await?
    {
        return Ok(());
    }

    user.remove_role(&role).await?;

    console.success(format!("Revoked role `{}` from user {}.", role.name, user.email));

    Ok(())
}

async fn pick_user_id(console: &mut Console, prompt: &str) -> laravel::Result<u64> {
    let users = User::query().order_by(User::email).get().await?;

    if users.is_empty() {
        return Err(laravel::Error::msg("No users found."));
    }

    let options = Arc::new(
        users
            .into_iter()
            .map(|user| {
                let label = format!("{} - {}", user.email, user.id);
                (user.id, user.email, label)
            })
            .collect::<Vec<_>>(),
    );

    let choice = console
        .ask(prompt)
        .required(true)
        .autocomplete({
            let options = Arc::clone(&options);
            move |input: &str| {
                let input = input.to_lowercase();
                options
                    .iter()
                    .filter(|(_, email, _)| email.to_lowercase().contains(&input))
                    .map(|(_, _, label)| label.clone())
                    .collect()
            }
        })
        .validate({
            let options = Arc::clone(&options);
            move |answer: &String| {
                if options.iter().any(|(_, _, label)| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a user from the list."))
                }
            }
        })
        .await?;

    Ok(options
        .iter()
        .find(|(_, _, label)| label == &choice)
        .map(|(id, _, _)| *id)
        .expect("BUG: choice was validated against options"))
}
