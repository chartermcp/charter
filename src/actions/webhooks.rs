//! Creating and changing outbound webhooks.

use laravel::model::{create, update};
use laravel::str::Uuid;
use serde_json::json;

use crate::models::{Webhook, WebhookDelivery, WebhookHeader};
use crate::support::names;
use crate::support::webhooks::{self, DEFAULT_SECRET_ENV};

#[derive(Clone, Debug)]
pub struct NewWebhook {
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub events: Vec<String>,
    pub secret_env: Option<String>,
    pub headers: Vec<WebhookHeader>,
}

#[derive(Clone, Debug, Default)]
pub struct WebhookChanges {
    pub name: Option<String>,
    pub url: Option<String>,
    pub enabled: Option<bool>,
    pub events: Option<Vec<String>>,
    pub secret_env: Option<Option<String>>,
    pub headers: Option<Vec<WebhookHeader>>,
}

pub fn validate_name(name: &str) -> Result<(), String> {
    names::validate_identifier(name)
}

pub async fn create_webhook(input: NewWebhook) -> laravel::Result<Webhook> {
    let name = names::normalize_identifier(&input.name);
    validate_name(&name).map_err(laravel::Error::msg)?;
    webhooks::validate_url(&input.url).map_err(laravel::Error::msg)?;
    validate_events(&input.events).map_err(laravel::Error::msg)?;
    validate_secret_env(input.secret_env.as_deref()).map_err(laravel::Error::msg)?;
    validate_headers(&input.headers).map_err(laravel::Error::msg)?;

    if name_is_taken(&name).await? {
        return Err(laravel::Error::msg(format!("a webhook named `{name}` already exists")));
    }

    create!(Webhook {
        name,
        url: input.url,
        enabled: input.enabled,
        events: json!(input.events),
        secret_env: normalize_secret_env(input.secret_env),
        headers: json!(input.headers),
    })
    .await
}

pub async fn update_webhook(mut webhook: Webhook, changes: WebhookChanges) -> laravel::Result<Webhook> {
    let name = match changes.name {
        Some(name) => {
            let name = names::normalize_identifier(&name);
            validate_name(&name).map_err(laravel::Error::msg)?;
            if name != webhook.name && name_is_taken(&name).await? {
                return Err(laravel::Error::msg(format!("a webhook named `{name}` already exists")));
            }
            name
        }
        None => webhook.name.clone(),
    };

    let url = match changes.url {
        Some(url) => {
            webhooks::validate_url(&url).map_err(laravel::Error::msg)?;
            url
        }
        None => webhook.url.clone(),
    };

    let enabled = changes.enabled.unwrap_or(webhook.enabled);

    let events = match changes.events {
        Some(events) => {
            validate_events(&events).map_err(laravel::Error::msg)?;
            json!(events)
        }
        None => webhook.events.clone(),
    };

    let secret_env = match changes.secret_env {
        Some(secret_env) => {
            validate_secret_env(secret_env.as_deref()).map_err(laravel::Error::msg)?;
            normalize_secret_env(secret_env)
        }
        None => webhook.secret_env.clone(),
    };

    let headers = match changes.headers {
        Some(headers) => {
            validate_headers(&headers).map_err(laravel::Error::msg)?;
            json!(headers)
        }
        None => webhook.headers.clone(),
    };

    update!(webhook {
        name,
        url,
        enabled,
        events,
        secret_env,
        headers,
    })
    .await?;

    Ok(webhook)
}

pub async fn set_enabled(mut webhook: Webhook, enabled: bool) -> laravel::Result<Webhook> {
    if webhook.enabled == enabled {
        return Ok(webhook);
    }

    update!(webhook { enabled }).await?;
    Ok(webhook)
}

pub async fn delete_webhook(mut webhook: Webhook) -> laravel::Result<()> {
    webhook.soft_delete().await
}

pub async fn find(reference: &str) -> laravel::Result<Webhook> {
    if let Ok(id) = reference.parse::<Uuid>() {
        return Webhook::find_live_or_fail(id).await;
    }

    Webhook::find_live_by_name_or_fail(&names::normalize_identifier(reference)).await
}

pub async fn find_delivery(id: Uuid) -> laravel::Result<WebhookDelivery> {
    WebhookDelivery::query()
        .filter(WebhookDelivery::id.eq(id))
        .first_or_fail()
        .await
}

pub async fn name_is_taken(name: &str) -> laravel::Result<bool> {
    let name = names::normalize_identifier(name);
    Webhook::query()
        .filter(Webhook::deleted_at.is_null() & Webhook::name.eq(name.as_str()))
        .exists()
        .await
}

pub fn validate_events(events: &[String]) -> Result<(), String> {
    if events.is_empty() {
        return Err(String::from("subscribe to at least one event"));
    }

    for event in events {
        if event.is_empty() {
            return Err(String::from("event names cannot be empty"));
        }
        if !webhooks::is_known_event(event) {
            return Err(format!("unknown event `{event}`"));
        }
    }

    Ok(())
}

fn validate_secret_env(secret_env: Option<&str>) -> Result<(), String> {
    let Some(secret_env) = secret_env.filter(|name| !name.is_empty()) else {
        return Ok(());
    };

    webhooks::validate_env_name(secret_env)
}

fn validate_headers(headers: &[WebhookHeader]) -> Result<(), String> {
    for header in headers {
        webhooks::validate_header(header)?;
    }

    Ok(())
}

fn normalize_secret_env(secret_env: Option<String>) -> Option<String> {
    secret_env
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty() && name != DEFAULT_SECRET_ENV)
}
