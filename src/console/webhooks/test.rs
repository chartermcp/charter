use laravel::console::{Console, command};

use crate::actions::webhooks;
use crate::console::error;
use crate::support::webhooks as webhook_support;

/// Send a signed ping to a webhook.
#[command("webhooks:test")]
pub async fn test_webhook(
    #[arg(required = false)] webhook: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let webhook = match webhook {
            Some(reference) => webhooks::find(&reference).await?,
            None => super::pick_webhook(console, "Which webhook would you like to test?").await?,
        };
        let delivery = webhook_support::enqueue_ping(&webhook).await?;

        if json {
            console.line(serde_json::to_string_pretty(&delivery)?);
        } else {
            console.info(format!("Ping queued for {} as delivery {}", webhook.name, delivery.id));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
