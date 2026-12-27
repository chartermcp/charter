use laravel::console::{Console, command};

use crate::actions::webhooks;
use crate::console::error;

/// Delete a webhook.
#[command("webhooks:delete")]
pub async fn delete_webhook(
    #[arg(required = false)] webhook: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let webhook = match webhook {
            Some(reference) => webhooks::find(&reference).await?,
            None => super::pick_webhook(console, "Which webhook would you like to delete?").await?,
        };

        if !console
            .confirm(format!("Delete webhook {}?", webhook.name))
            .default(false)
            .await?
        {
            return Ok(());
        }

        let name = webhook.name.clone();
        webhooks::delete_webhook(webhook).await?;

        if json {
            console.line(serde_json::json!({ "deleted": name }).to_string());
        } else {
            console.info(format!("Webhook {name} deleted successfully"));
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
