use laravel::console::{Console, command};

use crate::console::error;
use crate::models::Webhook;
use crate::support::webhooks;

/// List webhooks.
#[command("webhooks:list")]
pub async fn list_webhooks(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let mut webhooks = Webhook::all_live().await?;
        webhooks.sort_by(|a, b| a.name.cmp(&b.name));

        if webhooks.is_empty() {
            if crate::console::offer_to_create(console, "webhook", "webhooks").await? {
                error::propagate(super::create::create_webhook(None, None, None, json, console).await?)?;
            }
            return Ok(());
        }

        if json {
            console.line(serde_json::to_string_pretty(&webhooks)?);
            return Ok(());
        }

        console.table(
            ["Name", "URL", "Enabled", "Events", "Missing env", "ID"],
            webhooks.into_iter().map(|webhook| {
                let missing = webhooks::missing_env(&webhook);
                let events = webhook.event_list().join(", ");
                [
                    webhook.name,
                    webhook.url,
                    if webhook.enabled { "yes" } else { "no" }.to_string(),
                    events,
                    missing.join(", "),
                    webhook.id.to_string(),
                ]
            }),
        );

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
