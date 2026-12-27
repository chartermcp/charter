use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::{Charter, listing};
use crate::actions::webhooks;
use crate::models::{Webhook, WebhookDelivery, WebhookDeliveryAttempt};
use crate::support::webhooks as webhook_support;

#[derive(Deserialize, JsonSchema)]
struct WebhookRef {
    /// The webhook id or name.
    webhook: String,
}

#[derive(Deserialize, JsonSchema)]
struct ListDeliveries {
    /// Limit to one webhook, by id or name.
    webhook: Option<String>,
    /// How many deliveries to return. Defaults to 50, at most 200.
    limit: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct DeliveryRef {
    /// The delivery id.
    id: String,
}

#[tool_router(router = webhooks_router, vis = "pub(super)")]
impl Charter {
    #[tool(
        description = "List outbound webhooks. Returns event subscriptions and environment variable names, never secret values.",
        annotations(read_only_hint = true)
    )]
    async fn webhooks_list(&self) -> CallToolResult {
        self.run(async {
            let mut webhooks = Webhook::all_live().await?;
            webhooks.sort_by(|a, b| a.name.cmp(&b.name));
            listing("webhooks", &webhooks.iter().map(public_webhook).collect::<Vec<_>>())
        })
        .await
    }

    #[tool(
        description = "Show one webhook, including header env var names. Secret values are never returned.",
        annotations(read_only_hint = true)
    )]
    async fn webhooks_view(&self, Parameters(input): Parameters<WebhookRef>) -> CallToolResult {
        self.run(async {
            let webhook = webhooks::find(&input.webhook).await?;
            Ok(public_webhook(&webhook))
        })
        .await
    }

    #[tool(
        description = "List recent webhook deliveries, newest first.",
        annotations(read_only_hint = true)
    )]
    async fn webhook_deliveries_list(&self, Parameters(input): Parameters<ListDeliveries>) -> CallToolResult {
        self.run(async {
            let mut query = WebhookDelivery::query().order_by(WebhookDelivery::created_at.desc());
            if let Some(reference) = input.webhook {
                let webhook = webhooks::find(&reference).await?;
                query = query.filter(WebhookDelivery::webhook_id.eq(webhook.id));
            }
            let limit = input.limit.unwrap_or(50).clamp(1, 200);
            let deliveries = query.limit(limit).get().await?;
            listing("deliveries", &deliveries)
        })
        .await
    }

    #[tool(
        description = "Show one webhook delivery and each of its attempts.",
        annotations(read_only_hint = true)
    )]
    async fn webhook_delivery_view(&self, Parameters(input): Parameters<DeliveryRef>) -> CallToolResult {
        self.run(async {
            let id = input
                .id
                .parse()
                .map_err(|_| laravel::Error::msg("delivery id must be a UUID"))?;
            let delivery = webhooks::find_delivery(id).await?;
            let attempts = WebhookDeliveryAttempt::query()
                .filter(WebhookDeliveryAttempt::delivery_id.eq(delivery.id))
                .order_by(WebhookDeliveryAttempt::attempt)
                .get()
                .await?;

            Ok(json!({ "delivery": delivery, "attempts": attempts }))
        })
        .await
    }
}

fn public_webhook(webhook: &Webhook) -> serde_json::Value {
    json!({
        "id": webhook.id,
        "name": webhook.name,
        "url": webhook.url,
        "enabled": webhook.enabled,
        "events": webhook.event_list(),
        "secretEnv": webhook.secret_env,
        "signingEnv": webhook.signing_env(),
        "headers": webhook.header_list(),
        "missingEnv": webhook_support::missing_env(webhook),
        "createdAt": webhook.created_at.to_string(),
        "updatedAt": webhook.updated_at.to_string(),
    })
}
