use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::config::charter::Charter;
use crate::console::users::pick_user_id;
use crate::models::{User, normalize_email};
use crate::support::tokens;

use crate::console::error;

/// Issue an access token for a user. The token is shown once and cannot be recovered.
#[command("tokens:create")]
pub async fn create_token(
    #[arg(required = false)] email: Option<String>,
    #[arg(required = false)] name: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let user = match email {
            Some(email) => {
                User::query()
                    .filter(User::email.eq(normalize_email(&email)))
                    .first_or_fail()
                    .await?
            }
            None => {
                let id: Uuid = pick_user_id(console, "Which user is this token for?").await?;
                User::query().filter(User::id.eq(id)).first_or_fail().await?
            }
        };

        let name = name.unwrap_or_else(|| String::from("cli"));
        let ttl = laravel::config().section::<Charter>().token_ttl;

        let issued = tokens::issue(&user, &name, ttl).await?;

        console.success(format!(
            "Token `{}` issued for {}, valid until {}",
            issued.record.name, user.email, issued.record.expires_at
        ));
        console.line(format!("ID: {}", issued.record.id));
        console.line(issued.token);

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
