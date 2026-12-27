use laravel::console::{Console, command};

use crate::actions::webhooks;
use crate::console::error;

/// Disable a webhook.
#[command("webhooks:disable")]
pub async fn disable_webhook(
    #[arg(required = false)] webhook: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let webhook = match webhook {
            Some(reference) => webhooks::find(&reference).await?,
            None => super::pick_webhook(console, "Which webhook would you like to disable?").await?,
        };
        let webhook = webhooks::set_enabled(webhook, false).await?;

        if json {
            console.line(serde_json::to_string_pretty(&webhook)?);
        } else {
            console.info(format!("Webhook {} disabled", webhook.name));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
