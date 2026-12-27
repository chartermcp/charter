use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::actions::webhooks;
use crate::console::error;
use crate::models::WebhookDeliveryAttempt;

/// Inspect a webhook delivery and its attempts.
#[command("webhooks:delivery")]
pub async fn view_delivery(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => {
                return Err(laravel::Error::msg("pass the delivery id"));
            }
        };
        let delivery = webhooks::find_delivery(id).await?;
        let attempts = WebhookDeliveryAttempt::query()
            .filter(WebhookDeliveryAttempt::delivery_id.eq(delivery.id))
            .order_by(WebhookDeliveryAttempt::attempt)
            .get()
            .await?;

        if json {
            console.line(serde_json::to_string_pretty(&serde_json::json!({
                "delivery": delivery,
                "attempts": attempts,
            }))?);
            return Ok(());
        }

        console.line(format!("ID: {}", delivery.id));
        console.line(format!("Event: {}", delivery.event));
        console.line(format!("Status: {}", delivery.status));
        console.line(format!("Attempts: {}", delivery.attempts));
        if let Some(error) = &delivery.last_error {
            console.line(format!("Last error: {error}"));
        }
        console.table(
            ["Attempt", "Status", "Error", "Duration ms"],
            attempts.into_iter().map(|attempt| {
                [
                    attempt.attempt.to_string(),
                    attempt.status_code.map(|code| code.to_string()).unwrap_or_default(),
                    attempt.error.unwrap_or_default(),
                    attempt.duration_ms.to_string(),
                ]
            }),
        );

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
