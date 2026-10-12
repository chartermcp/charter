//! Database work for `charter webhooks`, after the arguments are complete.

use kernel::db::{CreateWebhook, UpdateWebhook, WebhookRow, Webhooks};
use kernel::ledger::Activity;
use kernel::types::Patch;
use serde_json::{Value, json};
use uuid::Uuid;

use super::json::{WebhookDeleted, WebhookListItem, WebhookView};
use super::{Draft, errors, validate};
use crate::{output, table};

const LS_COMMAND: &str = "charter webhooks ls";

pub(super) async fn list(webhooks: &Webhooks, json: bool) -> crate::Result<()> {
    let rows = webhooks.list().await.map_err(errors::render)?;
    if json {
        let payload: Vec<WebhookListItem<'_>> = rows.iter().map(WebhookListItem::from).collect();
        return crate::json::print(&payload);
    }
    if rows.is_empty() {
        output::status(format_args!("No webhooks."))?;
        return Ok(());
    }
    let table_rows: Vec<Vec<String>> = rows.iter().map(list_cells).collect();
    table::render(&["ID", "NAME", "URL", "EVENTS", "STATE"], &table_rows)
}

pub(super) async fn view(webhooks: &Webhooks, json: bool, name: &str) -> crate::Result<()> {
    let row = require(webhooks, name).await?;
    if json {
        crate::json::print(&WebhookView::from(&row))
    } else {
        table::key_values(&identity(&row))
    }
}

pub(super) async fn create(
    webhooks: &Webhooks,
    activity: &Activity,
    json: bool,
    draft: Draft,
) -> crate::Result<()> {
    validate::create(&draft).map_err(errors::invalid)?;
    let retry_config = draft
        .retry
        .as_ref()
        .map(validate::retry_column)
        .transpose()
        .map_err(errors::invalid)?;
    let field_ids = (!draft.field_ids.is_empty()).then(|| json!(draft.field_ids));
    let row = webhooks
        .create(CreateWebhook {
            name: draft.name,
            url: draft.url,
            event_pattern: draft.event_pattern,
            enabled: draft.enabled,
            headers: draft.headers,
            retry_config,
            field_ids,
        })
        .await
        .map_err(errors::render)?;
    crate::audit::webhook(activity, "webhook.created", &row).await;

    note(json, format_args!("Created webhook `{}`.", row.name))?;
    if json {
        crate::json::print(&WebhookView::from(&row))
    } else {
        table::record_or_id(&identity(&row), &row.id.to_string())
    }
}

pub(super) async fn update(
    webhooks: &Webhooks,
    activity: &Activity,
    json: bool,
    name: &str,
    patch: PatchDraft,
) -> crate::Result<()> {
    let row = require(webhooks, name).await?;
    validate::update(
        patch.url.as_deref(),
        patch.event_pattern.as_deref(),
        patch.headers.as_ref(),
        patch.retry.as_ref(),
    )
    .map_err(errors::invalid)?;
    let retry_config = match &patch.retry {
        Some(retry) => Patch::Set(validate::retry_column(retry).map_err(errors::invalid)?),
        None if patch.clear_retry => Patch::Clear,
        None => Patch::Unchanged,
    };
    let headers = match &patch.headers {
        Some(headers) => Patch::Set(headers.clone()),
        None if patch.clear_headers => Patch::Clear,
        None => Patch::Unchanged,
    };
    let field_ids = if patch.clear_field_ids {
        Patch::Clear
    } else if patch.field_ids.is_empty() {
        Patch::Unchanged
    } else {
        Patch::Set(json!(patch.field_ids))
    };
    let updated = webhooks
        .update(
            row.id,
            UpdateWebhook {
                url: patch.url,
                event_pattern: patch.event_pattern,
                enabled: None,
                headers,
                retry_config,
                field_ids,
            },
        )
        .await
        .map_err(errors::render)?
        .ok_or_else(|| missing(name))?;
    crate::audit::webhook(activity, "webhook.updated", &updated).await;

    note(json, format_args!("Updated webhook `{}`.", updated.name))?;
    changed(json, &updated)
}

pub(super) async fn set_enabled(
    webhooks: &Webhooks,
    activity: &Activity,
    json: bool,
    name: &str,
    enabled: bool,
) -> crate::Result<()> {
    let row = require(webhooks, name).await?;
    let updated = webhooks
        .update(
            row.id,
            UpdateWebhook {
                enabled: Some(enabled),
                ..UpdateWebhook::default()
            },
        )
        .await
        .map_err(errors::render)?
        .ok_or_else(|| missing(name))?;
    crate::audit::webhook(activity, "webhook.updated", &updated).await;
    let verb = if enabled { "Enabled" } else { "Disabled" };
    note(json, format_args!("{verb} webhook `{}`.", updated.name))?;
    changed(json, &updated)
}

pub(super) async fn delete(
    webhooks: &Webhooks,
    activity: &Activity,
    json: bool,
    name: &str,
) -> crate::Result<()> {
    let row = require(webhooks, name).await?;
    let deleted = webhooks.delete(row.id).await.map_err(errors::render)?;
    if !deleted {
        return Err(crate::CliError::new(
            crate::Code::RegistryConcurrentModification,
            format!("webhook `{name}` was deleted by something else while this command ran"),
        )
        .with_step("Re-run the command to see the current state."));
    }
    crate::audit::webhook(activity, "webhook.deleted", &row).await;
    note(json, format_args!("Deleted webhook `{}`.", row.name))?;
    if json {
        crate::json::print(&WebhookDeleted {
            id: row.id,
            name: &row.name,
        })?;
    }
    Ok(())
}

/// The optional columns `webhooks update` may change.
pub(super) struct PatchDraft {
    pub url: Option<String>,
    pub event_pattern: Option<String>,
    pub headers: Option<Value>,
    pub clear_headers: bool,
    pub retry: Option<Value>,
    pub clear_retry: bool,
    pub field_ids: Vec<String>,
    pub clear_field_ids: bool,
}

async fn require(webhooks: &Webhooks, name: &str) -> crate::Result<WebhookRow> {
    let row = if let Ok(id) = Uuid::parse_str(name) {
        webhooks.get(id).await.map_err(errors::render)?
    } else {
        webhooks.find_by_name(name).await.map_err(errors::render)?
    };
    row.ok_or_else(|| missing(name))
}

fn missing(name: &str) -> crate::CliError {
    crate::CliError::not_found(format!("no webhook named `{name}`"), LS_COMMAND)
}

fn changed(json: bool, row: &WebhookRow) -> crate::Result<()> {
    if json {
        crate::json::print(&WebhookView::from(row))
    } else {
        table::record_if_tty(&identity(row))
    }
}

fn list_cells(row: &WebhookRow) -> Vec<String> {
    vec![
        row.id.to_string(),
        row.name.clone(),
        row.url.clone(),
        row.event_pattern.clone(),
        state(row.enabled).to_owned(),
    ]
}

fn identity(row: &WebhookRow) -> Vec<(&'static str, String)> {
    vec![
        ("id", row.id.to_string()),
        ("name", row.name.clone()),
        ("url", row.url.clone()),
        ("events", row.event_pattern.clone()),
        ("state", state(row.enabled).to_owned()),
        ("headers", json_cell(row.headers.as_ref())),
        ("retry", json_cell(row.retry_config.as_ref())),
        ("fields", json_cell(row.field_ids.as_ref())),
    ]
}

fn json_cell(value: Option<&Value>) -> String {
    value.map_or_else(|| "—".to_owned(), ToString::to_string)
}

const fn state(enabled: bool) -> &'static str {
    if enabled { "enabled" } else { "disabled" }
}

fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}
