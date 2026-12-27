use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::webhooks::{self, NewWebhook, WebhookChanges};
use crate::models::{Webhook, WebhookDelivery, WebhookDeliveryAttempt, WebhookHeader};
use crate::support::webhooks as webhook_support;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebhookRow {
    id: Uuid,
    name: String,
    url: String,
    enabled: bool,
    events: Vec<String>,
    secret_env: Option<String>,
    signing_env: String,
    headers: Vec<WebhookHeader>,
    missing_env: Vec<String>,
    last_delivery_status: Option<String>,
    last_delivery_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeliveryRow {
    id: Uuid,
    webhook_id: Uuid,
    event: String,
    status: String,
    attempts: i32,
    last_status_code: Option<i32>,
    last_error: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AttemptRow {
    id: Uuid,
    delivery_id: Uuid,
    attempt: i32,
    status_code: Option<i32>,
    error: Option<String>,
    duration_ms: i32,
    created_at: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreWebhookInput {
    #[validate(required)]
    pub name: String,
    #[validate(required)]
    pub url: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub secret_env: Option<String>,
    #[serde(default)]
    pub headers: Vec<WebhookHeaderInput>,
}

#[laravel::input]
pub struct WebhookHeaderInput {
    pub name: String,
    pub value_env: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateWebhookInput {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub events: Option<Vec<String>>,
    #[serde(default)]
    pub secret_env: Option<String>,
    #[serde(default)]
    pub headers: Option<Vec<WebhookHeaderInput>>,
}

pub async fn index() -> laravel::Result<Page> {
    let mut webhooks = Webhook::all_live().await?;
    webhooks.sort_by(|a, b| a.name.cmp(&b.name));

    let mut rows = Vec::with_capacity(webhooks.len());
    for webhook in webhooks {
        rows.push(row_for(&webhook).await?);
    }

    let missing = webhook_support::missing_enabled_env().await?;

    Ok(inertia::render(
        "console/webhooks/Index",
        props! {
            webhooks => rows,
            missingEnv => missing.into_iter().map(|(name, vars)| json_missing(name, vars)).collect::<Vec<_>>(),
            eventCatalog => event_catalog(),
        },
    ))
}

pub async fn store(Valid(input): Valid<StoreWebhookInput>) -> laravel::Result<Redirect> {
    if let Err(error) = webhooks::create_webhook(NewWebhook {
        name: input.name,
        url: input.url,
        enabled: input.enabled.unwrap_or(true),
        events: input.events,
        secret_env: input.secret_env,
        headers: headers_from(input.headers),
    })
    .await
    {
        let message = error.to_string();
        invalid!(webhook_error_field(&message) => message);
    }

    inertia::flash("toast", "Webhook created.")?;
    Ok(Redirect::to("/console/webhooks"))
}

pub async fn show(webhook: Webhook) -> laravel::Result<Page> {
    if webhook.deleted_at.is_some() {
        return Err(laravel::Error::msg("webhook not found"));
    }

    let deliveries = WebhookDelivery::query()
        .filter(WebhookDelivery::webhook_id.eq(webhook.id))
        .order_by(WebhookDelivery::created_at.desc())
        .limit(50)
        .get()
        .await?;

    let mut delivery_rows = Vec::with_capacity(deliveries.len());
    let mut attempts = Vec::new();
    for delivery in &deliveries {
        delivery_rows.push(delivery_row(delivery));
        let found = WebhookDeliveryAttempt::query()
            .filter(WebhookDeliveryAttempt::delivery_id.eq(delivery.id))
            .order_by(WebhookDeliveryAttempt::attempt)
            .get()
            .await?;
        attempts.extend(found.into_iter().map(attempt_row));
    }

    Ok(inertia::render(
        "console/webhooks/Show",
        props! {
            webhook => row_for(&webhook).await?,
            deliveries => delivery_rows,
            attempts => attempts,
            eventCatalog => event_catalog(),
        },
    ))
}

pub async fn update(webhook: Webhook, Valid(input): Valid<UpdateWebhookInput>) -> laravel::Result<Redirect> {
    let id = webhook.id;
    if let Err(error) = webhooks::update_webhook(
        webhook,
        WebhookChanges {
            name: input.name,
            url: input.url,
            enabled: input.enabled,
            events: input.events,
            secret_env: input.secret_env.map(Some),
            headers: input.headers.map(headers_from),
        },
    )
    .await
    {
        let message = error.to_string();
        invalid!(webhook_error_field(&message) => message);
    }

    inertia::flash("toast", "Webhook updated.")?;
    Ok(Redirect::to(format!("/console/webhooks/{id}")))
}

pub async fn destroy(webhook: Webhook) -> laravel::Result<Redirect> {
    webhooks::delete_webhook(webhook).await?;
    inertia::flash("toast", "Webhook deleted.")?;
    Ok(Redirect::to("/console/webhooks"))
}

async fn row_for(webhook: &Webhook) -> laravel::Result<WebhookRow> {
    let last = WebhookDelivery::query()
        .filter(WebhookDelivery::webhook_id.eq(webhook.id))
        .order_by(WebhookDelivery::created_at.desc())
        .first()
        .await?;

    Ok(WebhookRow {
        id: webhook.id,
        name: webhook.name.clone(),
        url: webhook.url.clone(),
        enabled: webhook.enabled,
        events: webhook.event_list(),
        secret_env: webhook.secret_env.clone(),
        signing_env: webhook.signing_env().to_string(),
        headers: webhook.header_list(),
        missing_env: webhook_support::missing_env(webhook),
        last_delivery_status: last.as_ref().map(|delivery| delivery.status.clone()),
        last_delivery_at: last.map(|delivery| delivery.created_at.to_string()),
    })
}

fn delivery_row(delivery: &WebhookDelivery) -> DeliveryRow {
    DeliveryRow {
        id: delivery.id,
        webhook_id: delivery.webhook_id,
        event: delivery.event.clone(),
        status: delivery.status.clone(),
        attempts: delivery.attempts,
        last_status_code: delivery.last_status_code,
        last_error: delivery.last_error.clone(),
        created_at: delivery.created_at.to_string(),
    }
}

fn attempt_row(attempt: WebhookDeliveryAttempt) -> AttemptRow {
    AttemptRow {
        id: attempt.id,
        delivery_id: attempt.delivery_id,
        attempt: attempt.attempt,
        status_code: attempt.status_code,
        error: attempt.error,
        duration_ms: attempt.duration_ms,
        created_at: attempt.created_at.to_string(),
    }
}

fn headers_from(headers: Vec<WebhookHeaderInput>) -> Vec<WebhookHeader> {
    headers
        .into_iter()
        .filter(|header| !header.name.trim().is_empty() || !header.value_env.trim().is_empty())
        .map(|header| WebhookHeader {
            name: header.name,
            value_env: header.value_env,
        })
        .collect()
}

fn json_missing(name: String, vars: Vec<String>) -> serde_json::Value {
    serde_json::json!({ "name": name, "vars": vars })
}

fn event_catalog() -> Vec<serde_json::Value> {
    webhook_support::event_catalog()
        .iter()
        .map(|group| {
            serde_json::json!({
                "label": group.label,
                "events": group.events.iter().map(|event| {
                    serde_json::json!({ "value": event.value, "label": event.label })
                }).collect::<Vec<_>>(),
            })
        })
        .collect()
}

fn webhook_error_field(message: &str) -> &'static str {
    if message.contains("environment variable") || message.contains("header") {
        "headers"
    } else if message.contains("URL") || message.contains("https") {
        "url"
    } else if message.contains("event") {
        "events"
    } else {
        "name"
    }
}
