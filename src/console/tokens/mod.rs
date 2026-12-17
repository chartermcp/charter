//! Console commands for managing access tokens.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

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
    if !AccessToken::query().filter(live_token()).exists().await? {
        return Err(laravel::Error::msg("no active tokens found"));
    }

    Ok(console
        .search(prompt, |query: String| async move {
            let mut tokens = AccessToken::query().filter(live_token());

            if !query.is_empty() {
                tokens = tokens.filter(AccessToken::name.contains(&query));
            }

            let tokens = tokens.order_by(AccessToken::name).limit(15).get().await?;

            Ok(tokens.into_iter().map(|token| Choice::new(token.id, token.name)))
        })
        .placeholder("Search by name")
        .await?)
}

/// Not revoked, and not expired as of this call.
fn live_token() -> laravel::db::Condition {
    AccessToken::revoked_at.is_null() & !AccessToken::expires_at.is_past()
}
