use laravel::console::{Console, command};

use crate::actions::webhooks;
use crate::console::error;
use crate::models::WebhookDelivery;

/// List webhook deliveries.
#[command("webhooks:deliveries")]
pub async fn list_deliveries(
    #[arg(required = false)] webhook: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let mut query = WebhookDelivery::query().order_by(WebhookDelivery::created_at.desc());

        if let Some(reference) = webhook {
            let webhook = webhooks::find(&reference).await?;
            query = query.filter(WebhookDelivery::webhook_id.eq(webhook.id));
        }

        let deliveries = query.limit(50).get().await?;

        if json {
            console.line(serde_json::to_string_pretty(&deliveries)?);
            return Ok(());
        }

        if deliveries.is_empty() {
            console.info("No deliveries found.");
            return Ok(());
        }

        console.table(
            ["ID", "Event", "Status", "Attempts", "Last status", "Error"],
            deliveries.into_iter().map(|delivery| {
                [
                    delivery.id.to_string(),
                    delivery.event,
                    delivery.status,
                    delivery.attempts.to_string(),
                    delivery
                        .last_status_code
                        .map(|code| code.to_string())
                        .unwrap_or_default(),
                    delivery.last_error.unwrap_or_default(),
                ]
            }),
        );

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
