//! Console commands for managing access tokens.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
use crate::models::AccessToken;

pub mod create;
pub mod list;
pub mod revoke;

/// Manage access tokens.
#[command("tokens")]
pub async fn tokens(#[arg(required = false)] subcommand: Option<String>, console: &mut Console) -> laravel::Result<()> {
    let subcommand = match subcommand.as_deref() {
        Some(subcommand) => subcommand,
        None => {
            console
                .choice(
                    "Please select a subcommand:",
                    [
                        Choice::new("create", "Issue a new access token"),
                        Choice::new("list", "List access tokens"),
                        Choice::new("revoke", "Revoke an access token"),
                    ],
                )
                .await?
        }
    };

    match subcommand {
        "list" => list::list_tokens(console).await?,
        "create" => create::create_token(None, None, console).await?,
        "revoke" => revoke::revoke_token(None, console).await?,
        _ => console.error("Invalid subcommand provided."),
    }

    Ok(())
}

async fn pick_token_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    let tokens = AccessToken::query()
        .filter(AccessToken::revoked_at.is_null())
        .order_by(AccessToken::created_at)
        .get()
        .await?
        .into_iter()
        .filter(AccessToken::is_live)
        .collect::<Vec<_>>();

    if tokens.is_empty() {
        return Err(laravel::Error::msg("no active tokens found"));
    }

    pick(
        console,
        prompt,
        "token",
        tokens.into_iter().map(|token| Entry::identified(token.id, token.name)),
    )
    .await
}
