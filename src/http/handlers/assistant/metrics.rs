//! Assistant metrics for the console, including the conversation drawer.

use std::collections::HashMap;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::ToSpan;
use serde::Serialize;

use crate::actions::assistant_metrics::{
    self, ConversationMetrics, ConversationRow, FilterOptions, Filters, Totals, UserUsage,
};
use crate::models::{AiSetting, AssistantRun, AssistantRunStatus, User};
use crate::support::auth_gates;

const CHAT_URL: &str = "/console/assistant";
const METRICS_URL: &str = "/console/assistant/metrics";
const DELETED_USER: &str = "Deleted user";
const TERMINAL: &str = "Terminal";

#[laravel::query]
pub struct MetricsQuery {
    #[serde(default)]
    pub window: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub conversation: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Hours24,
    Days7,
    Days30,
    Days90,
}

impl Window {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some("24h") => Self::Hours24,
            Some("30d") => Self::Days30,
            Some("90d") => Self::Days90,
            _ => Self::Days7,
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::Days90 => "90d",
        }
    }

    fn since(self) -> laravel::Result<laravel::time::Timestamp> {
        let now = laravel::now();
        Ok(match self {
            Self::Hours24 => now.minus(24.hours()).timestamp(),
            Self::Days7 => now.minus(6.days()).start_of_day()?.timestamp(),
            Self::Days30 => now.minus(29.days()).start_of_day()?.timestamp(),
            Self::Days90 => now.minus(89.days()).start_of_day()?.timestamp(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UserFilter {
    All,
    Terminal,
    User(Uuid),
}

impl UserFilter {
    fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).filter(|value| !value.is_empty() && *value != "all") {
            Some("terminal") => Self::Terminal,
            Some(value) => value.parse().map(Self::User).unwrap_or(Self::All),
            None => Self::All,
        }
    }

    fn key(self) -> String {
        match self {
            Self::All => String::new(),
            Self::Terminal => "terminal".to_owned(),
            Self::User(id) => id.to_string(),
        }
    }

    fn apply(self, filters: &mut Filters) {
        match self {
            Self::All => {}
            Self::Terminal => filters.terminal_only = true,
            Self::User(id) => filters.user_id = Some(id),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FilterProps {
    provider: String,
    model: String,
    user: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OptionUser {
    id: String,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    providers: Vec<String>,
    models: Vec<String>,
    users: Vec<OptionUser>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    user_id: Option<Uuid>,
    name: String,
    conversations: i64,
    runs: i64,
    input_tokens: i64,
    output_tokens: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConversationListItem {
    id: String,
    user_id: Option<Uuid>,
    user_name: String,
    runs: i64,
    model: Option<String>,
    tools: i64,
    tokens: i64,
    duration_ms: i64,
    last_run_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DrawerRun {
    id: Uuid,
    status: AssistantRunStatus,
    tool_calls: i64,
    tokens: i64,
    duration_ms: Option<i64>,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolMix {
    tool: String,
    calls: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectedConversation {
    id: String,
    user_id: Option<Uuid>,
    user_name: String,
    last_run_at: String,
    totals: Totals,
    duration: assistant_metrics::Latency,
    models: Vec<assistant_metrics::ModelUsage>,
    tools: Vec<assistant_metrics::ToolUsage>,
    runs: Vec<DrawerRun>,
    tool_mix: Vec<ToolMix>,
}

pub async fn index(Query(query): Query<MetricsQuery>) -> laravel::Result<Page> {
    let window = Window::parse(query.window.as_deref());
    let provider = trim_filter(query.provider);
    let model = trim_filter(query.model);
    let user = UserFilter::parse(query.user.as_deref());
    let conversation = trim_filter(query.conversation);

    let mut filters = Filters {
        since: Some(window.since()?),
        provider: provider.clone(),
        model: model.clone(),
        ..Filters::default()
    };
    user.apply(&mut filters);

    let today = Filters {
        since: Some(laravel::now().start_of_day()?.timestamp()),
        ..filters.clone()
    };
    let terminal = Filters {
        terminal_only: true,
        user_id: None,
        ..filters.clone()
    };

    let selected = match conversation.as_deref() {
        Some(id) => Some(
            assistant_metrics::for_conversation(id)
                .await?
                .ok_or_else(|| laravel::abort(404))?,
        ),
        None => None,
    };

    let (summary, conversations, options, today_runs, terminal_runs, setting_enabled) = task::try_join!(
        assistant_metrics::summary(&filters),
        assistant_metrics::conversations(&filters),
        assistant_metrics::filter_options(&filters),
        assistant_metrics::run_count(&today),
        assistant_metrics::run_count(&terminal),
        AiSetting::is_enabled(),
    )?;

    let names = load_names(&options, selected.as_ref()).await?;
    let (conversation_rows, conversation_total) = conversations;
    let people = people(&summary.users, &names);
    let conversations = conversation_rows
        .into_iter()
        .map(|row| conversation_item(row, &names))
        .collect::<Vec<_>>();
    let options = options_props(options, &names);
    let selected_conversation = selected.map(|metrics| drawer(metrics, &names));
    let assistant_enabled = !auth_gates::charter().disable_ai && setting_enabled;

    Ok(inertia::render(
        "console/assistant/Metrics",
        props! {
            window => window.key(),
            filters => FilterProps {
                provider: provider.unwrap_or_default(),
                model: model.unwrap_or_default(),
                user: user.key(),
            },
            options => options,
            summary => summary,
            people => people,
            conversations => conversations,
            conversationTotal => conversation_total,
            todayRuns => today_runs,
            terminalRuns => terminal_runs,
            selectedConversation => selected_conversation,
            assistantEnabled => assistant_enabled,
            chatUrl => CHAT_URL,
            metricsUrl => METRICS_URL,
        },
    ))
}

async fn load_names(
    options: &FilterOptions,
    selected: Option<&ConversationMetrics>,
) -> laravel::Result<HashMap<Uuid, String>> {
    let mut ids = options.user_ids.clone();
    if let Some(user_id) = selected.and_then(|metrics| metrics.user_id) {
        ids.push(user_id);
    }
    ids.sort_unstable();
    ids.dedup();

    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(User::query()
        .filter(User::id.is_in(&ids))
        .get()
        .await?
        .into_iter()
        .map(|user| (user.id, user.name))
        .collect())
}

fn people(users: &[UserUsage], names: &HashMap<Uuid, String>) -> Vec<Person> {
    users
        .iter()
        .map(|usage| Person {
            user_id: usage.user_id,
            name: display_name(usage.user_id, names),
            conversations: usage.totals.conversations,
            runs: usage.totals.runs,
            input_tokens: usage.totals.input_tokens,
            output_tokens: usage.totals.output_tokens,
        })
        .collect()
}

fn conversation_item(row: ConversationRow, names: &HashMap<Uuid, String>) -> ConversationListItem {
    ConversationListItem {
        user_name: display_name(row.user_id, names),
        id: row.id,
        user_id: row.user_id,
        runs: row.runs,
        model: row.model,
        tools: row.tools,
        tokens: row.tokens,
        duration_ms: row.duration_ms,
        last_run_at: row.last_run_at.to_string(),
    }
}

fn options_props(options: FilterOptions, names: &HashMap<Uuid, String>) -> Options {
    let mut users = options
        .user_ids
        .into_iter()
        .map(|id| OptionUser {
            id: id.to_string(),
            name: display_name(Some(id), names),
        })
        .collect::<Vec<_>>();
    users.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
    if options.has_terminal {
        users.push(OptionUser {
            id: "terminal".to_owned(),
            name: TERMINAL.to_owned(),
        });
    }

    Options {
        providers: options.providers,
        models: options.models,
        users,
    }
}

fn drawer(metrics: ConversationMetrics, names: &HashMap<Uuid, String>) -> SelectedConversation {
    let last_run_at = metrics
        .runs
        .last()
        .map(|run| run.created_at.to_string())
        .unwrap_or_default();
    let runs = metrics.runs.iter().map(drawer_run).collect();
    let tool_mix = metrics
        .metrics
        .tools
        .iter()
        .map(|usage| ToolMix {
            tool: usage.tool.clone(),
            calls: usage.calls,
        })
        .collect();

    SelectedConversation {
        id: metrics.conversation_id,
        user_name: display_name(metrics.user_id, names),
        user_id: metrics.user_id,
        last_run_at,
        totals: metrics.metrics.totals,
        duration: metrics.metrics.duration,
        models: metrics.metrics.models,
        tools: metrics.metrics.tools,
        runs,
        tool_mix,
    }
}

fn drawer_run(run: &AssistantRun) -> DrawerRun {
    DrawerRun {
        id: run.id,
        status: run.status,
        tool_calls: run.tool_calls,
        tokens: run.input_tokens + run.output_tokens,
        duration_ms: run.duration_ms,
        created_at: run.created_at.to_string(),
    }
}

fn display_name(user_id: Option<Uuid>, names: &HashMap<Uuid, String>) -> String {
    match user_id {
        None => TERMINAL.to_owned(),
        Some(id) => names.get(&id).cloned().unwrap_or_else(|| DELETED_USER.to_owned()),
    }
}

fn trim_filter(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
