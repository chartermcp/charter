use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::{Charter, to_json};
use crate::actions::ledger::{self, Filters};

const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 500;

#[derive(Deserialize, JsonSchema)]
struct ListLedger {
    /// Actions to match, such as `role.created`. `*` is a wildcard, as in `role.*` or `*.deleted`.
    action: Option<Vec<String>>,
    /// Who acted: a user id, an email, or `system` for actions with no user.
    actor: Option<String>,
    /// Only actors who held this role when they acted.
    actor_role: Option<String>,
    /// The affected user, by id or email.
    user: Option<String>,
    /// The record acted on: `role`, or `role:editor`.
    object: Option<String>,
    /// Entries involving this role, by name or id.
    role: Option<String>,
    /// Entries involving this resource, by name or id.
    resource: Option<String>,
    /// Where the action came from: `cli`, `api` or `mcp`.
    source: Option<String>,
    /// Only entries since `30m`, `2h`, `7d`, `2w`, a date (`2026-12-01`) or a timestamp.
    since: Option<String>,
    /// Only entries before that time.
    until: Option<String>,
    /// Text to find in the action, actor, record name or recorded data.
    search: Option<String>,
    /// How many entries to return. Defaults to 50, at most 500.
    limit: Option<u64>,
    /// Return the oldest entries first. Newest first by default.
    oldest: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct ViewLedgerEntry {
    /// The entry id, or the first characters of it.
    id: String,
}

#[derive(Deserialize, JsonSchema)]
struct LedgerHistory {
    /// The record, as `role:editor`, `user:ada@example.com` or an id.
    object: String,
    /// How many of the latest entries to return. Defaults to 100, at most 500.
    limit: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct LedgerSummary {
    /// How far back to look: `30m`, `2h`, `7d`, `2w` or a date. Defaults to `7d`.
    since: Option<String>,
}

#[tool_router(router = ledger_router, vis = "pub(super)")]
impl Charter {
    #[tool(
        description = "Search the ledger, the append-only record of every change, newest first.",
        annotations(read_only_hint = true)
    )]
    async fn ledger_list(&self, Parameters(input): Parameters<ListLedger>) -> CallToolResult {
        self.run(async {
            let filters = Filters {
                action: input.action.unwrap_or_default(),
                actor: input.actor,
                actor_role: input.actor_role,
                user: input.user,
                object: input.object,
                role: input.role,
                resource: input.resource,
                source: input.source,
                since: input.since,
                until: input.until,
                search: input.search,
            };

            let limit = input.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
            let page = ledger::list(
                filters.resolve().await?.condition(),
                limit,
                input.oldest.unwrap_or(false),
            )
            .await?;

            Ok(json!({
                "total": page.total,
                "count": page.entries.len(),
                "entries": to_json(&page.entries)?,
            }))
        })
        .await
    }

    #[tool(description = "Show one ledger entry in full.", annotations(read_only_hint = true))]
    async fn ledger_view(&self, Parameters(ViewLedgerEntry { id }): Parameters<ViewLedgerEntry>) -> CallToolResult {
        self.run(async { Ok(json!({ "entry": to_json(&ledger::find_by_prefix(&id).await?)? })) })
            .await
    }

    #[tool(
        description = "Show everything that happened to one record, oldest first.",
        annotations(read_only_hint = true)
    )]
    async fn ledger_history(&self, Parameters(input): Parameters<LedgerHistory>) -> CallToolResult {
        self.run(async {
            let record = ledger::resolve_record(&input.object).await?;
            let entries = ledger::history(&record, input.limit.unwrap_or(100).clamp(1, MAX_LIMIT)).await?;

            Ok(json!({
                "record": { "type": record.kind, "id": record.id, "label": record.label },
                "count": entries.len(),
                "entries": to_json(&entries)?,
            }))
        })
        .await
    }

    #[tool(
        description = "Summarize ledger activity: the busiest actions and actors, and entries per day.",
        annotations(read_only_hint = true)
    )]
    async fn ledger_summary(&self, Parameters(input): Parameters<LedgerSummary>) -> CallToolResult {
        self.run(async {
            let summary = ledger::summary(input.since.as_deref().unwrap_or("7d")).await?;

            Ok(summary.to_json())
        })
        .await
    }
}
