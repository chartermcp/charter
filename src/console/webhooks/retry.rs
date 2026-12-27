use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::actions::webhooks;
use crate::console::error;
use crate::support::webhooks as webhook_support;

/// Retry a failed webhook delivery.
#[command("webhooks:retry")]
pub async fn retry_delivery(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = id.ok_or_else(|| laravel::Error::msg("pass the delivery id"))?;
        let delivery = webhooks::find_delivery(id).await?;
        let delivery = webhook_support::retry(delivery).await?;

        if json {
            console.line(serde_json::to_string_pretty(&delivery)?);
        } else {
            console.info(format!("Retry queued for delivery {}", delivery.id));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
