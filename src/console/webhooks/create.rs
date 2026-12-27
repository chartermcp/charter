use laravel::console::{Console, command};

use crate::actions::webhooks::{self, NewWebhook};
use crate::console::error;
use crate::models::WebhookHeader;

/// Create a webhook.
#[command("webhooks:create")]
pub async fn create_webhook(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] url: Option<String>,
    #[arg(required = false)] events: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let name = match name {
            Some(name) => name,
            None => console.ask("Name of the webhook").required(true).await?,
        };
        let url = match url {
            Some(url) => url,
            None => console.ask("Destination URL").required(true).await?,
        };
        let events = match events {
            Some(events) => super::parse_events(&events),
            None => super::pick_events(console, &[String::from("record.*")]).await?,
        };

        let webhook = webhooks::create_webhook(NewWebhook {
            name,
            url,
            enabled: true,
            events,
            secret_env: None,
            headers: Vec::<WebhookHeader>::new(),
        })
        .await?;

        if json {
            console.line(serde_json::to_string_pretty(&webhook)?);
        } else {
            console.info(format!("Webhook {} created successfully", webhook.name));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
