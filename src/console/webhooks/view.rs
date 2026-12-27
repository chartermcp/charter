use laravel::console::{Console, command};

use crate::actions::webhooks;
use crate::console::error;
use crate::support::webhooks as webhook_support;

/// Show a webhook.
#[command("webhooks:view")]
pub async fn view_webhook(
    #[arg(required = false)] webhook: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let webhook = match webhook {
            Some(reference) => webhooks::find(&reference).await?,
            None => super::pick_webhook(console, "Which webhook would you like to view?").await?,
        };

        if json {
            console.line(serde_json::to_string_pretty(&webhook)?);
            return Ok(());
        }

        console.line(format!("Name: {}", webhook.name));
        console.line(format!("URL: {}", webhook.url));
        console.line(format!("Enabled: {}", if webhook.enabled { "yes" } else { "no" }));
        console.line(format!("Events: {}", webhook.event_list().join(", ")));
        console.line(format!("Secret env: {}", webhook.signing_env()));
        for header in webhook.header_list() {
            console.line(format!("Header: {} from {}", header.name, header.value_env));
        }
        let missing = webhook_support::missing_env(&webhook);
        if !missing.is_empty() {
            console.warn(format!("Missing env: {}", missing.join(", ")));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
