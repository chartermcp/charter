//! Console commands for managing access tokens.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
use crate::models::AccessToken;

use crate::console::error;

pub mod create;
pub mod list;
pub mod revoke;

/// Manage access tokens.
#[command("tokens")]
pub async fn tokens(
    #[arg(required = false)] subcommand: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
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
            "list" => error::propagate(list::list_tokens(json, console).await?)?,
            "create" => error::propagate(create::create_token(None, None, json, console).await?)?,
            "revoke" => error::propagate(revoke::revoke_token(None, json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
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
