use laravel::console::{Console, command};

use crate::models::{AccessToken, User};

use crate::console::error;

/// List access tokens.
#[command("tokens:list")]
pub async fn list_tokens(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let tokens = AccessToken::query().order_by(AccessToken::created_at).get().await?;

        if tokens.is_empty() {
            console.info("No tokens found.");
            return Ok(());
        }

        let mut rows = Vec::with_capacity(tokens.len());

        for token in tokens {
            let user = User::query().filter(User::id.eq(token.user_id)).first().await?;
            rows.push([
                token.id.to_string(),
                token.name.clone(),
                user.map_or_else(|| token.user_id.to_string(), |user| user.email),
                token.expires_at.to_string(),
                token.status().as_str().to_string(),
            ]);
        }

        console.table(["ID", "Name", "User", "Expires", "Status"], rows);

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
