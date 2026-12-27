//! Outbound webhook matching, signing, SSRF checks, and delivery.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{LazyLock, PoisonError, RwLock};
use std::time::Instant;

use hmac::{Hmac, Mac};
use laravel::config::app::Environment;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};
use sha2::Sha256;

use crate::events::{WebhookDispatching, WebhookFailed, WebhookFinalFailure, WebhookSucceeded};
use crate::jobs::SendWebhook;
use crate::models::{LedgerEntry, Webhook, WebhookDelivery, WebhookDeliveryAttempt, WebhookHeader};

/// In-process snapshot of enabled webhooks so record writes do not query `_webhooks` every time.
#[derive(Default)]
pub struct EnabledWebhooks {
    inner: RwLock<Option<Vec<Webhook>>>,
}

impl EnabledWebhooks {
    pub fn forget(&self) {
        *self.inner.write().unwrap_or_else(PoisonError::into_inner) = None;
    }

    async fn load(&self) -> laravel::Result<Vec<Webhook>> {
        if let Some(cached) = self.inner.read().unwrap_or_else(PoisonError::into_inner).clone() {
            return Ok(cached);
        }

        let loaded = Webhook::query()
            .filter(Webhook::deleted_at.is_null() & Webhook::enabled.eq(true))
            .get()
            .await?;
        *self.inner.write().unwrap_or_else(PoisonError::into_inner) = Some(loaded.clone());
        Ok(loaded)
    }
}

pub const DEFAULT_SECRET_ENV: &str = "CHARTER_WEBHOOK_SECRET";
pub const MAX_ATTEMPTS: i32 = 3;
const RESERVED_HEADERS: &[&str] = &["signature", "webhook-id", "timestamp", "content-type", "host"];

type HmacSha256 = Hmac<Sha256>;

/// True when `pattern` is an exact action or a `*` glob such as `record.*`.
pub fn matches_action(pattern: &str, action: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == action;
    }

    glob_match(pattern, action)
}

pub fn matches_webhook(webhook: &Webhook, action: &str) -> bool {
    let events = webhook.event_list();
    events.is_empty() || events.iter().any(|pattern| matches_action(pattern, action))
}

/// Grouped ledger actions and wildcards a webhook may subscribe to.
pub fn event_catalog() -> &'static [EventGroup] {
    EVENT_CATALOG
}

pub fn event_values() -> impl Iterator<Item = &'static str> {
    EVENT_CATALOG
        .iter()
        .flat_map(|group| group.events.iter().map(|event| event.value))
}

pub fn is_known_event(event: &str) -> bool {
    KNOWN_EVENTS.contains(event)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventGroup {
    pub label: &'static str,
    pub events: &'static [EventOption],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventOption {
    pub value: &'static str,
    pub label: &'static str,
}

const fn event(value: &'static str) -> EventOption {
    EventOption { value, label: value }
}

static EVENT_CATALOG: &[EventGroup] = &[
    EventGroup {
        label: "Wildcards",
        events: &[
            event("*"),
            event("record.*"),
            event("resource.*"),
            event("field.*"),
            event("user.*"),
            event("role.*"),
            event("permission.*"),
            event("token.*"),
            event("ai_provider_key.*"),
            event("webhook.*"),
            event("*.created"),
            event("*.updated"),
            event("*.deleted"),
            event("*.restored"),
            event("*.assigned"),
            event("*.revoked"),
            event("*.attached"),
            event("*.detached"),
            event("*.binding_updated"),
        ],
    },
    EventGroup {
        label: "Records",
        events: &[
            event("record.created"),
            event("record.updated"),
            event("record.deleted"),
        ],
    },
    EventGroup {
        label: "Resources",
        events: &[
            event("resource.created"),
            event("resource.updated"),
            event("resource.deleted"),
            event("resource.restored"),
        ],
    },
    EventGroup {
        label: "Fields",
        events: &[
            event("field.created"),
            event("field.updated"),
            event("field.deleted"),
            event("field.restored"),
            event("field.attached"),
            event("field.detached"),
            event("field.binding_updated"),
        ],
    },
    EventGroup {
        label: "Users",
        events: &[
            event("user.created"),
            event("user.updated"),
            event("user.deleted"),
            event("user.restored"),
        ],
    },
    EventGroup {
        label: "Roles",
        events: &[
            event("role.created"),
            event("role.updated"),
            event("role.deleted"),
            event("role.restored"),
            event("role.assigned"),
            event("role.revoked"),
        ],
    },
    EventGroup {
        label: "Permissions",
        events: &[
            event("permission.created"),
            event("permission.updated"),
            event("permission.deleted"),
            event("permission.restored"),
        ],
    },
    EventGroup {
        label: "API tokens",
        events: &[
            event("token.created"),
            event("token.updated"),
            event("token.deleted"),
            event("token.restored"),
        ],
    },
    EventGroup {
        label: "Assistant keys",
        events: &[
            event("ai_provider_key.created"),
            event("ai_provider_key.updated"),
            event("ai_provider_key.deleted"),
            event("ai_provider_key.restored"),
        ],
    },
    EventGroup {
        label: "Webhooks",
        events: &[
            event("webhook.created"),
            event("webhook.updated"),
            event("webhook.deleted"),
            event("webhook.restored"),
        ],
    },
];

static KNOWN_EVENTS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| event_values().collect());

pub fn env_value(name: &str) -> Option<String> {
    if let Some(value) = laravel::config()
        .get::<crate::config::webhooks::WebhookEnv>()
        .and_then(|env| env.get(name))
    {
        return Some(value);
    }

    std::env::var(name).ok().filter(|value| !value.is_empty())
}

pub fn missing_env(webhook: &Webhook) -> Vec<String> {
    let mut missing = Vec::new();
    let secret = webhook.signing_env();

    if env_value(secret).is_none() {
        missing.push(secret.to_string());
    }

    for header in webhook.header_list() {
        if env_value(&header.value_env).is_none() && !missing.iter().any(|name| name == &header.value_env) {
            missing.push(header.value_env);
        }
    }

    missing
}

pub async fn missing_enabled_env() -> laravel::Result<Vec<(String, Vec<String>)>> {
    let mut reports = Vec::new();

    for webhook in live_enabled().await? {
        let missing = missing_env(&webhook);
        if !missing.is_empty() {
            reports.push((webhook.name, missing));
        }
    }

    Ok(reports)
}

pub async fn warn_missing_env_on_boot() {
    if matches!(laravel::config().app.env, Environment::Testing) {
        return;
    }

    let reports = match missing_enabled_env().await {
        Ok(reports) => reports,
        Err(error) => {
            tracing::warn!(%error, "could not check webhook environment variables");
            return;
        }
    };

    for (name, missing) in reports {
        tracing::warn!(
            webhook = %name,
            missing = %missing.join(", "),
            "webhook is missing environment variables"
        );
    }
}

pub fn start_serve_worker() {
    if matches!(laravel::config().app.env, Environment::Testing) {
        return;
    }

    if !is_serve_process() {
        return;
    }

    let connection = std::env::var("QUEUE_CONNECTION").unwrap_or_else(|_| String::from("database"));
    if connection == "sync" || connection == "discard" {
        return;
    }

    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            tracing::warn!(%error, "could not start the webhook queue worker");
            return;
        }
    };

    if let Err(error) = std::process::Command::new(exe)
        .args(["queue:work", "--sleep=1"])
        .stdin(std::process::Stdio::null())
        .spawn()
    {
        tracing::warn!(%error, "could not start the webhook queue worker");
    }
}

/// Enqueue a delivery for every enabled webhook that matches `entry`. Failures are logged, never
/// returned, so a webhook problem cannot undo the write that produced the ledger entry.
pub async fn fanout(entry: &LedgerEntry) {
    if entry.action.starts_with("webhook.") {
        forget_enabled().await;
    }

    if let Err(error) = enqueue_matching(entry).await {
        tracing::error!(
            ledger.entry_id = %entry.id,
            ledger.action = %entry.action,
            %error,
            "could not enqueue webhook deliveries"
        );
    }
}

pub async fn enqueue_matching(entry: &LedgerEntry) -> laravel::Result<()> {
    for webhook in live_enabled().await? {
        if matches_webhook(&webhook, &entry.action) {
            enqueue(&webhook, Some(entry.id), &entry.action, payload_for(Uuid::nil(), entry)).await?;
        }
    }

    Ok(())
}

pub async fn enqueue_ping(webhook: &Webhook) -> laravel::Result<WebhookDelivery> {
    let payload = json!({
        "id": "",
        "event": "webhook.test",
        "occurred_at": laravel::now().to_string(),
        "source": "cli",
        "actor": Value::Null,
        "object": { "type": "webhook", "id": webhook.id.to_string(), "label": webhook.name },
        "scope": Value::Null,
        "data": { "ping": true },
    });

    enqueue(webhook, None, "webhook.test", payload).await
}

pub async fn retry(delivery: WebhookDelivery) -> laravel::Result<WebhookDelivery> {
    if delivery.status == "succeeded" {
        return Err(laravel::Error::msg("only failed or pending deliveries can be retried"));
    }

    let mut delivery = delivery;
    update!(delivery {
        status: "pending",
        last_error: None::<String>,
    })
    .await?;

    SendWebhook {
        delivery_id: delivery.id,
    }
    .dispatch()
    .await?;

    Ok(delivery)
}

/// Send one attempt for `delivery_id`. The job always finishes Ok so a failed destination cannot
/// fail the write that queued it; retries are delayed redispatches.
pub async fn deliver(delivery_id: Uuid) -> laravel::Result<()> {
    let mut delivery = WebhookDelivery::query()
        .filter(WebhookDelivery::id.eq(delivery_id))
        .first_or_fail()
        .await?;

    if delivery.status == "succeeded" {
        return Ok(());
    }

    let webhook = match Webhook::query()
        .filter(Webhook::id.eq(delivery.webhook_id) & Webhook::deleted_at.is_null())
        .first()
        .await?
    {
        Some(webhook) if webhook.enabled => webhook,
        _ => {
            fail_final(&mut delivery, None, "webhook is missing or disabled").await?;
            return Ok(());
        }
    };

    WebhookDispatching {
        delivery_id: delivery.id,
        webhook_id: webhook.id,
        event: delivery.event.clone(),
    }
    .dispatch()
    .await?;

    let attempt = delivery.attempts + 1;
    let started = Instant::now();
    let outcome = send_once(&webhook, &delivery).await;
    let duration_ms = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);

    match outcome {
        Ok(status) if (200..300).contains(&status) => {
            record_attempt(delivery.id, attempt, Some(i32::from(status)), None, duration_ms).await?;
            update!(delivery {
                status: "succeeded",
                attempts: attempt,
                last_status_code: Some(i32::from(status)),
                last_error: None::<String>,
            })
            .await?;
            WebhookSucceeded {
                delivery_id: delivery.id,
                webhook_id: webhook.id,
                status,
            }
            .dispatch()
            .await?;
        }
        Ok(status) => {
            let error = format!("webhook responded with HTTP {status}");
            after_failure(&mut delivery, &webhook, attempt, Some(status), &error, duration_ms).await?;
        }
        Err(error) => {
            after_failure(&mut delivery, &webhook, attempt, None, &error, duration_ms).await?;
        }
    }

    Ok(())
}

pub fn validate_url(url: &str) -> Result<(), String> {
    let parsed = ParsedUrl::parse(url)?;
    let local = allows_loopback_http();

    if parsed.scheme == "http" {
        if !(local && parsed.is_loopback_host()) {
            return Err(String::from(
                "webhook URLs must use https, except http on loopback in local or testing",
            ));
        }
    } else if parsed.scheme != "https" {
        return Err(String::from("webhook URLs must use https"));
    }

    if let Some(ip) = parsed.literal_ip()
        && ip_blocked(ip, local && parsed.is_loopback_host())
    {
        return Err(String::from("webhook URL points at a private or local address"));
    }

    Ok(())
}

pub async fn assert_destination_allowed(url: &str) -> Result<(), String> {
    validate_url(url)?;

    if matches!(laravel::config().app.env, Environment::Testing) {
        return Ok(());
    }

    let parsed = ParsedUrl::parse(url)?;
    if parsed.literal_ip().is_some() {
        return Ok(());
    }

    let local = allows_loopback_http();
    let addresses = tokio::net::lookup_host((parsed.host.as_str(), parsed.port))
        .await
        .map_err(|error| format!("could not resolve webhook host: {error}"))?;

    for address in addresses {
        if ip_blocked(address.ip(), local && parsed.is_loopback_host()) {
            return Err(String::from("webhook URL resolves to a private or local address"));
        }
    }

    Ok(())
}

pub fn validate_env_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(String::from("environment variable name cannot be empty"));
    };

    if !(first.is_ascii_uppercase() || first == '_') {
        return Err(format!(
            "`{name}` must be an environment variable name, not a literal value"
        ));
    }

    if !chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_') {
        return Err(format!(
            "`{name}` must be an environment variable name, not a literal value"
        ));
    }

    Ok(())
}

pub fn validate_header(header: &WebhookHeader) -> Result<(), String> {
    if header.name.trim().is_empty() {
        return Err(String::from("header name cannot be empty"));
    }

    if RESERVED_HEADERS
        .iter()
        .any(|reserved| header.name.eq_ignore_ascii_case(reserved))
    {
        return Err(format!("header `{}` is reserved", header.name));
    }

    validate_env_name(&header.value_env)
}

pub fn sign(secret: &str, body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("BUG: HMAC accepts any key length");
    mac.update(body);
    hex(&mac.finalize().into_bytes())
}

pub async fn warm_enabled() {
    if let Err(error) = live_enabled().await {
        tracing::warn!(%error, "could not warm the enabled webhook cache");
    }
}

async fn forget_enabled() {
    match laravel::resolve::<EnabledWebhooks>().await {
        Ok(cache) => cache.forget(),
        Err(error) => tracing::warn!(%error, "could not forget the enabled webhook cache"),
    }
}

async fn live_enabled() -> laravel::Result<Vec<Webhook>> {
    match laravel::resolve::<EnabledWebhooks>().await {
        Ok(cache) => cache.load().await,
        Err(_) => {
            Webhook::query()
                .filter(Webhook::deleted_at.is_null() & Webhook::enabled.eq(true))
                .get()
                .await
        }
    }
}

async fn enqueue(
    webhook: &Webhook,
    event_id: Option<Uuid>,
    event: &str,
    mut payload: Value,
) -> laravel::Result<WebhookDelivery> {
    let delivery = create!(WebhookDelivery {
        webhook_id: webhook.id,
        event_id,
        event: event.to_string(),
        payload: payload.clone(),
        status: "pending",
        attempts: 0,
        last_status_code: None::<i32>,
        last_error: None::<String>,
    })
    .await?;

    if let Some(object) = payload.as_object_mut() {
        object.insert("id".into(), json!(delivery.id.to_string()));
    }

    let mut delivery = delivery;
    update!(delivery { payload }).await?;

    SendWebhook {
        delivery_id: delivery.id,
    }
    .dispatch()
    .await?;

    Ok(delivery)
}

fn payload_for(delivery_id: Uuid, entry: &LedgerEntry) -> Value {
    json!({
        "id": delivery_id.to_string(),
        "event": entry.action,
        "occurred_at": entry.occurred_at.to_string(),
        "source": entry.context.get("source").cloned().unwrap_or(json!("cli")),
        "actor": entry.subject,
        "object": entry.object,
        "scope": entry.scope,
        "data": entry.data,
    })
}

async fn send_once(webhook: &Webhook, delivery: &WebhookDelivery) -> Result<u16, String> {
    assert_destination_allowed(&webhook.url).await?;

    let missing = missing_env(webhook);
    if !missing.is_empty() {
        return Err(format!("missing environment variables: {}", missing.join(", ")));
    }

    let secret = env_value(webhook.signing_env()).expect("BUG: missing_env already checked the secret");
    let body = serde_json::to_vec(&delivery.payload).map_err(|error| error.to_string())?;
    let signature = sign(&secret, &body);

    let mut request = client::post(&webhook.url)
        .timeout(3.seconds())
        .header("Content-Type", "application/json")
        .header("Signature", signature)
        .header("Webhook-Id", delivery.id.to_string())
        .body(
            String::from_utf8(body).map_err(|error| error.to_string())?,
            "application/json",
        );

    for header in webhook.header_list() {
        let value = env_value(&header.value_env).expect("BUG: missing_env already checked header env vars");
        request = request.header(&header.name, value);
    }

    match request.await {
        Ok(response) => Ok(response.status().as_u16()),
        Err(error) => Err(error.to_string()),
    }
}

async fn after_failure(
    delivery: &mut WebhookDelivery,
    webhook: &Webhook,
    attempt: i32,
    status: Option<u16>,
    error: &str,
    duration_ms: i32,
) -> laravel::Result<()> {
    record_attempt(
        delivery.id,
        attempt,
        status.map(i32::from),
        Some(error.to_string()),
        duration_ms,
    )
    .await?;

    update!(delivery {
        attempts: attempt,
        last_status_code: status.map(i32::from),
        last_error: Some(error.to_string()),
    })
    .await?;

    WebhookFailed {
        delivery_id: delivery.id,
        webhook_id: webhook.id,
        attempt,
        error: error.to_string(),
    }
    .dispatch()
    .await?;

    if attempt >= MAX_ATTEMPTS {
        fail_final(delivery, status.map(i32::from), error).await?;
        WebhookFinalFailure {
            delivery_id: delivery.id,
            webhook_id: webhook.id,
            error: error.to_string(),
        }
        .dispatch()
        .await?;
        return Ok(());
    }

    let delay = if attempt == 1 { 10.seconds() } else { 100.seconds() };
    SendWebhook {
        delivery_id: delivery.id,
    }
    .dispatch()
    .delay(delay)
    .await?;

    Ok(())
}

async fn fail_final(delivery: &mut WebhookDelivery, status: Option<i32>, error: &str) -> laravel::Result<()> {
    update!(delivery {
        status: "failed",
        last_status_code: status,
        last_error: Some(error.to_string()),
    })
    .await
}

async fn record_attempt(
    delivery_id: Uuid,
    attempt: i32,
    status_code: Option<i32>,
    error: Option<String>,
    duration_ms: i32,
) -> laravel::Result<()> {
    create!(WebhookDeliveryAttempt {
        delivery_id,
        attempt,
        status_code,
        error,
        duration_ms,
    })
    .await?;

    Ok(())
}

fn allows_loopback_http() -> bool {
    matches!(laravel::config().app.env, Environment::Local | Environment::Testing)
}

fn ip_blocked(ip: IpAddr, allow_loopback: bool) -> bool {
    if allow_loopback && ip.is_loopback() {
        return false;
    }

    match ip {
        IpAddr::V4(ip) => ipv4_blocked(ip),
        IpAddr::V6(ip) => ipv6_blocked(ip),
    }
}

fn ipv4_blocked(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.octets()[0] == 100 && (ip.octets()[1] & 0b1100_0000) == 0b0100_0000
}

fn ipv6_blocked(ip: Ipv6Addr) -> bool {
    ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_multicast()
}

fn is_serve_process() -> bool {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None | Some("serve") => true,
        Some(_) => false,
    }
}

fn glob_match(pattern: &str, action: &str) -> bool {
    let parts = pattern.split('*').collect::<Vec<_>>();
    if parts.len() == 1 {
        return pattern == action;
    }

    let mut rest = action;
    if let Some(first) = parts.first()
        && !first.is_empty()
    {
        let Some(stripped) = rest.strip_prefix(first) else {
            return false;
        };
        rest = stripped;
    }

    for (index, part) in parts.iter().enumerate().skip(1) {
        if part.is_empty() {
            continue;
        }

        if index == parts.len() - 1 {
            return rest.ends_with(part);
        }

        let Some(found) = rest.find(part) else {
            return false;
        };
        rest = &rest[found + part.len()..];
    }

    true
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

struct ParsedUrl {
    scheme: String,
    host: String,
    port: u16,
}

impl ParsedUrl {
    fn parse(url: &str) -> Result<Self, String> {
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| String::from("webhook URL must include a scheme"))?;
        let scheme = scheme.to_ascii_lowercase();
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() {
            return Err(String::from("webhook URL must include a host"));
        }

        let (host, port) = split_host_port(authority, &scheme)?;

        Ok(Self { scheme, host, port })
    }

    fn is_loopback_host(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost")
            || self.host == "127.0.0.1"
            || self.host == "::1"
            || self.host == "[::1]"
    }

    fn literal_ip(&self) -> Option<IpAddr> {
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        host.parse().ok()
    }
}

fn split_host_port(authority: &str, scheme: &str) -> Result<(String, u16), String> {
    let default_port = if scheme == "https" { 443 } else { 80 };

    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest
            .split_once(']')
            .ok_or_else(|| String::from("webhook URL has an invalid IPv6 host"))?;
        let port = if let Some(port) = after.strip_prefix(':') {
            port.parse()
                .map_err(|_| String::from("webhook URL has an invalid port"))?
        } else {
            default_port
        };
        return Ok((format!("[{host}]"), port));
    }

    if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return Ok((authority.to_string(), default_port));
        }
        let port = port
            .parse()
            .map_err(|_| String::from("webhook URL has an invalid port"))?;
        return Ok((host.to_string(), port));
    }

    Ok((authority.to_string(), default_port))
}
