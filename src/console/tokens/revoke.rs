use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::support::tokens;

use super::pick_token_id;

use crate::console::error;

/// Revoke an access token. It stops working immediately.
#[command("tokens:revoke")]
pub async fn revoke_token(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => pick_token_id(console, "Which token would you like to revoke?").await?,
        };

        let token = tokens::revoke(id).await?;

        console.success(format!("Token `{}` revoked", token.name));

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
