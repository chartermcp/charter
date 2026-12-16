use std::borrow::Cow;

use laravel::console::{Console, command};

use crate::models::Role;

use crate::console::error;

/// List roles.
#[command("roles:list")]
pub async fn list_roles(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let roles = Role::all_live().await?;

        if roles.is_empty() {
            if crate::console::offer_to_create(console, "role", "roles").await? {
                error::propagate(super::create::create_role(None, None, json, console).await?)?;
            }
            return Ok(());
        }

        console.table(
            ["Name", "Description", "ID"],
            roles.into_iter().map(|role| {
                [
                    Cow::Owned(role.name),
                    match role.description {
                        Some(description) => Cow::Owned(description),
                        None => Cow::Borrowed(""),
                    },
                    Cow::Owned(role.id.to_string()),
                ]
            }),
        );

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
