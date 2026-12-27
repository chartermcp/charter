//! Console commands for managing outbound webhooks.

use laravel::console::{Choice, Console, command};

use crate::console::error;
use crate::models::Webhook;
use crate::support::webhooks as webhook_support;

pub mod create;
pub mod delete;
pub mod deliveries;
pub mod delivery;
pub mod disable;
pub mod enable;
pub mod list;
pub mod retry;
pub mod test;
pub mod update;
pub mod view;

/// Manage outbound webhooks.
#[command("webhooks")]
pub async fn webhooks(
    #[arg(required = false)] subcommand: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let subcommand = match subcommand.as_deref() {
            Some(subcommand) => subcommand,
            None => {
                console
                    .choice(
                        "Please select a subcommand:",
                        [
                            Choice::new("list", "List webhooks"),
                            Choice::new("create", "Create a webhook"),
                            Choice::new("view", "View a webhook"),
                            Choice::new("update", "Update a webhook"),
                            Choice::new("delete", "Delete a webhook"),
                            Choice::new("enable", "Enable a webhook"),
                            Choice::new("disable", "Disable a webhook"),
                            Choice::new("deliveries", "List deliveries"),
                            Choice::new("delivery", "Inspect a delivery"),
                            Choice::new("test", "Send a signed ping"),
                            Choice::new("retry", "Retry a failed delivery"),
                        ],
                    )
                    .await?
            }
        };

        match subcommand {
            "list" => error::propagate(list::list_webhooks(json, console).await?)?,
            "create" => error::propagate(create::create_webhook(None, None, None, json, console).await?)?,
            "view" => error::propagate(view::view_webhook(None, json, console).await?)?,
            "update" => error::propagate(update::update_webhook(None, None, None, None, json, console).await?)?,
            "delete" => error::propagate(delete::delete_webhook(None, json, console).await?)?,
            "enable" => error::propagate(enable::enable_webhook(None, json, console).await?)?,
            "disable" => error::propagate(disable::disable_webhook(None, json, console).await?)?,
            "deliveries" => error::propagate(deliveries::list_deliveries(None, json, console).await?)?,
            "delivery" => error::propagate(delivery::view_delivery(None, json, console).await?)?,
            "test" => error::propagate(test::test_webhook(None, json, console).await?)?,
            "retry" => error::propagate(retry::retry_delivery(None, json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

pub(super) async fn pick_webhook(console: &mut Console, prompt: &str) -> laravel::Result<Webhook> {
    let webhooks = Webhook::all_live().await?;
    if webhooks.is_empty() {
        return Err(laravel::Error::msg("no webhooks found"));
    }

    let id = console
        .search(prompt, |query: String| async move {
            let mut found = Webhook::query().filter(Webhook::deleted_at.is_null());
            if !query.is_empty() {
                found = found.filter(Webhook::name.contains(&query));
            }
            let found = found.order_by(Webhook::name).limit(15).get().await?;
            Ok(found.into_iter().map(|webhook| Choice::new(webhook.id, webhook.name)))
        })
        .placeholder("Search by name")
        .await?;

    Webhook::find_live_or_fail(id).await
}

pub(super) fn parse_events(events: &str) -> Vec<String> {
    events
        .split(',')
        .map(str::trim)
        .filter(|event| !event.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub(super) async fn pick_events(console: &mut Console, defaults: &[String]) -> laravel::Result<Vec<String>> {
    let choices = webhook_support::event_values()
        .map(|value| Choice::new(value.to_string(), value))
        .collect::<Vec<_>>();
    let selected = console
        .multiselect("Events", choices)
        .default(defaults.to_vec())
        .await?;

    if selected.is_empty() {
        return Err(laravel::Error::msg("subscribe to at least one event"));
    }

    Ok(selected)
}
