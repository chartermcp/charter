use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};

use crate::actions::ledger::{self, Filters};
use crate::models::LedgerEntry;

#[laravel::query]
pub struct LedgerQuery {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LedgerEntryRow {
    id: laravel::str::Uuid,
    action: String,
    actor: String,
    actor_roles: Vec<String>,
    object_type: Option<String>,
    object_id: Option<String>,
    object_label: String,
    source: String,
    summary: String,
    data: Value,
    scope: Option<Value>,
    context: Value,
    occurred_at: String,
}

pub async fn index(Query(query): Query<LedgerQuery>) -> laravel::Result<Page> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let source = trim_opt(query.source);
    let action = trim_opt(query.action);
    let actor = trim_opt(query.actor);
    let since = trim_opt(query.since);
    let search = trim_opt(query.search);

    let filters = Filters {
        action: action.iter().cloned().collect(),
        actor: actor.clone(),
        source: source.clone(),
        since: since.clone(),
        search: search.clone(),
        ..Filters::default()
    };

    let (entries, total, filter_error) = match filters.resolve().await {
        Ok(resolved) => {
            let page = ledger::list(resolved.condition(), limit, false).await?;
            let rows = page.entries.into_iter().map(serialize_entry).collect::<Vec<_>>();
            (rows, page.total, None)
        }
        Err(error) => (Vec::new(), 0, Some(error.to_string())),
    };

    Ok(inertia::render(
        "console/ledger/Index",
        props! {
            entries => entries,
            total => total,
            limit => limit,
            filterError => filter_error,
            filters => json!({
                "source": source.unwrap_or_default(),
                "action": action.unwrap_or_default(),
                "actor": actor.unwrap_or_default(),
                "since": since.unwrap_or_default(),
                "search": search.unwrap_or_default(),
            }),
        },
    ))
}

fn serialize_entry(entry: LedgerEntry) -> LedgerEntryRow {
    let actor = entry.actor_label();
    let object_label = entry.object_label();
    let source = entry.source();
    let summary = entry.summary();

    let actor_roles = entry
        .subject
        .as_ref()
        .and_then(|subject| subject.get("roles"))
        .and_then(Value::as_array)
        .map(|roles| {
            roles
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let object_type = entry
        .object
        .as_ref()
        .and_then(|object| object.get("type"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let object_id = entry
        .object
        .as_ref()
        .and_then(|object| object.get("id"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    LedgerEntryRow {
        id: entry.id,
        action: entry.action,
        actor,
        actor_roles,
        object_type,
        object_id,
        object_label,
        source,
        summary,
        data: entry.data,
        scope: entry.scope,
        context: entry.context,
        occurred_at: entry.occurred_at.to_string(),
    }
}

fn trim_opt(raw: Option<String>) -> Option<String> {
    raw.map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
