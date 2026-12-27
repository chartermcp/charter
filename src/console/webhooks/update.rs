use laravel::console::{Console, command};

use crate::actions::webhooks::{self, WebhookChanges};
use crate::console::error;

/// Update a webhook.
#[command("webhooks:update")]
pub async fn update_webhook(
    #[arg(required = false)] webhook: Option<String>,
    #[arg(long)] url: Option<String>,
    #[arg(long)] events: Option<String>,
    #[arg(long)] secret_env: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let webhook = match webhook {
            Some(reference) => webhooks::find(&reference).await?,
            None => super::pick_webhook(console, "Which webhook would you like to update?").await?,
        };

        let url = match url {
            Some(url) => Some(url),
            None if json => None,
            None => Some(console.ask("Destination URL").default(&webhook.url).await?),
        };
        let events = match events {
            Some(events) => Some(super::parse_events(&events)),
            None if json => None,
            None => Some(super::pick_events(console, &webhook.event_list()).await?),
        };
        let secret_env = secret_env.map(|secret_env| Some(secret_env).filter(|name| !name.is_empty()));

        let webhook = webhooks::update_webhook(
            webhook,
            WebhookChanges {
                url,
                events,
                secret_env,
                ..WebhookChanges::default()
            },
        )
        .await?;

        if json {
            console.line(serde_json::to_string_pretty(&webhook)?);
        } else {
            console.info(format!("Webhook {} updated successfully", webhook.name));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
