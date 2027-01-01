//! Reading Assistant metrics for one conversation or across all of them.

use std::collections::BTreeMap;

use laravel::db::{self, AssertSqlSafe, Condition, col};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::{ErrorContext, task};
use serde::Serialize;

use crate::ai::failure::FailureKind;
use crate::models::{AssistantRun, AssistantRunStatus};

const RUNS: &str = "_assistant_runs";
const TOOL_CALLS: &str = "_assistant_tool_calls";
const DAY: &str = "to_char(created_at, 'YYYY-MM-DD')";
const CONVERSATION_KEY: &str = "coalesce(conversation_id, id::text)";
const CONVERSATION_LIST_LIMIT: u64 = 50;
const CONVERSATION_LIST_SQL: &str = "coalesce(conversation_id, id::text) as id, \
     (array_agg(user_id order by created_at desc, id desc))[1] as user_id, \
     (array_agg(model order by created_at desc, id desc))[1] as model, \
     count(*) as runs, \
     coalesce(sum(tool_calls), 0)::bigint as tools, \
     coalesce(sum(input_tokens + output_tokens), 0)::bigint as tokens, \
     coalesce(sum(duration_ms), 0)::bigint as duration_ms, \
     max(created_at) as last_run_at";
const CONVERSATION_COUNT_SQL: &str = "count(distinct coalesce(conversation_id, id::text)) as total";

const SUMMED: &[&str] = &[
    "model_calls",
    "tool_calls",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "prompt_chars",
    "output_chars",
];

/// Which runs a summary covers. Every field that is set must match.
///
/// `terminal_only` selects runs with no user (`charter assistant`) and is distinct from
/// leaving `user_id` unset, which includes every runner.
#[derive(Clone, Debug, Default)]
pub struct Filters {
    pub since: Option<Timestamp>,
    pub until: Option<Timestamp>,
    pub user_id: Option<Uuid>,
    pub terminal_only: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
}

impl Filters {
    fn condition(&self) -> Condition {
        let user = if self.terminal_only {
            Some(col("user_id").is_null())
        } else {
            self.user_id.map(|id| col("user_id").eq(id))
        };

        db::all([
            self.since.map(|since| col("created_at").ge(since)),
            self.until.map(|until| col("created_at").le(until)),
            user,
            self.provider.as_deref().map(|provider| col("provider").eq(provider)),
            self.model.as_deref().map(|model| col("model").eq(model)),
        ])
    }

    /// Time window only, for filter chips that should stay available while other filters change.
    fn window(&self) -> Self {
        Self {
            since: self.since,
            until: self.until,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    /// A run stopped before its conversation existed counts as its own conversation.
    pub conversations: i64,
    pub runs: i64,
    pub active_users: i64,
    pub model_calls: i64,
    pub tool_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub prompt_chars: i64,
    pub output_chars: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Averages {
    pub model_calls: f64,
    pub tool_calls: f64,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub prompt_chars: f64,
    pub output_chars: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Latency {
    pub avg_ms: Option<f64>,
    pub p95_ms: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Truncations {
    /// Runs that reached their step limit.
    pub step_limit: i64,
    /// Runs whose last reply hit the output token limit.
    pub output_limit: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, db::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ToolUsage {
    pub tool: String,
    pub calls: i64,
    pub completed: i64,
    pub failed: i64,
    pub skipped: i64,
    pub abandoned: i64,
    pub avg_ms: Option<f64>,
    pub p95_ms: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    pub provider: String,
    pub model: Option<String>,
    pub totals: Totals,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserUsage {
    /// `None` groups the runs from `charter assistant`.
    pub user_id: Option<Uuid>,
    pub totals: Totals,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayUsage {
    /// `YYYY-MM-DD`.
    pub day: String,
    pub totals: Totals,
}

/// Combined metrics for a set of runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub totals: Totals,
    pub runs_per_conversation: f64,
    pub per_conversation: Averages,
    pub per_run: Averages,
    pub outcomes: BTreeMap<AssistantRunStatus, i64>,
    pub failures: BTreeMap<FailureKind, i64>,
    pub truncations: Truncations,
    pub duration: Latency,
    pub time_to_first_token: Latency,
    pub models: Vec<ModelUsage>,
    pub tools: Vec<ToolUsage>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    #[serde(flatten)]
    pub metrics: Metrics,
    pub users: Vec<UserUsage>,
    pub days: Vec<DayUsage>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMetrics {
    pub conversation_id: String,
    pub user_id: Option<Uuid>,
    #[serde(flatten)]
    pub metrics: Metrics,
    /// Oldest first, each with its `tool_call_log`.
    pub runs: Vec<AssistantRun>,
}

/// Summarize the runs that match `filters`.
pub async fn summary(filters: &Filters) -> laravel::Result<Summary> {
    let condition = filters.condition();

    let (metrics, users, days) = task::try_join!(
        measure(&condition),
        grouped(&condition, Some("user_id::text"), None, "count(*) desc, 1"),
        grouped(&condition, Some(DAY), None, "1"),
    )?;

    let users = users
        .into_iter()
        .map(|group| {
            Ok(UserUsage {
                user_id: group
                    .key
                    .as_deref()
                    .map(str::parse)
                    .transpose()
                    .context("invalid user id in Assistant metrics")?,
                totals: group.totals(),
            })
        })
        .collect::<laravel::Result<_>>()?;

    let mut days: Vec<DayUsage> = days
        .into_iter()
        .map(|group| DayUsage {
            totals: group.totals(),
            day: group.key.unwrap_or_default(),
        })
        .collect();

    if let Some(since) = filters.since {
        let until = filters.until.unwrap_or_else(|| laravel::now().timestamp());
        days = fill_days(days, since, until)?;
    }

    Ok(Summary { metrics, users, days })
}

/// Recent conversations that match `filters`, newest last-run first. Capped at 50.
/// The second value is how many conversations matched, including those past the cap.
pub async fn conversations(filters: &Filters) -> laravel::Result<(Vec<ConversationRow>, i64)> {
    let condition = filters.condition();

    let (rows, total) = task::try_join!(
        db::table(RUNS)
            .filter(condition.clone())
            .select([db::raw!(CONVERSATION_LIST_SQL)])
            .group_by([db::raw!(AssertSqlSafe(CONVERSATION_KEY))])
            .order_by(db::raw!("max(created_at)").desc())
            .order_by(db::raw!(AssertSqlSafe(CONVERSATION_KEY)).desc())
            .limit(CONVERSATION_LIST_LIMIT)
            .get::<ConversationRow>(),
        count_conversations(&condition),
    )?;

    Ok((rows, total))
}

/// Distinct providers, models, and runners in the time window, ignoring other filters.
pub async fn filter_options(filters: &Filters) -> laravel::Result<FilterOptions> {
    let condition = filters.window().condition();

    let (providers, models, runners) = task::try_join!(
        distinct_values(&condition, "provider"),
        distinct_values(&condition, "model"),
        distinct_runners(&condition),
    )?;

    let has_terminal = runners.iter().any(Option::is_none);
    let user_ids = runners.into_iter().flatten().collect();

    Ok(FilterOptions {
        providers,
        models,
        user_ids,
        has_terminal,
    })
}

/// Count runs that match `filters`.
pub async fn run_count(filters: &Filters) -> laravel::Result<i64> {
    i64::try_from(db::table(RUNS).filter(filters.condition()).count().await?)
        .context("assistant run count overflowed i64")
}

/// Metrics for one conversation, even a deleted one. Returns `None` when it has no runs.
/// A run stopped before its conversation existed is addressed by the run id.
pub async fn for_conversation(id: &str) -> laravel::Result<Option<ConversationMetrics>> {
    let mut belongs = AssistantRun::conversation_id.eq(id);
    if let Ok(run_id) = id.parse::<Uuid>() {
        belongs |= AssistantRun::conversation_id.is_null() & AssistantRun::id.eq(run_id);
    }

    let runs = AssistantRun::query()
        .filter(belongs)
        .with(AssistantRun::tool_call_log)
        .order_by(AssistantRun::created_at.asc())
        .order_by(AssistantRun::id.asc())
        .get()
        .await?;

    let Some(first) = runs.first() else {
        return Ok(None);
    };

    Ok(Some(ConversationMetrics {
        conversation_id: id.to_owned(),
        user_id: first.user_id,
        metrics: measure(&conversation_condition(id)).await?,
        runs,
    }))
}

fn conversation_condition(id: &str) -> Condition {
    match id.parse::<Uuid>() {
        Ok(run_id) => col("conversation_id").eq(id) | (col("conversation_id").is_null() & col("id").eq(run_id)),
        Err(_) => col("conversation_id").eq(id),
    }
}

fn fill_days(days: Vec<DayUsage>, since: Timestamp, until: Timestamp) -> laravel::Result<Vec<DayUsage>> {
    let mut by_day: BTreeMap<String, DayUsage> = days.into_iter().map(|day| (day.day.clone(), day)).collect();
    let mut cursor = since.in_tz("UTC")?.start_of_day()?;
    let end = until.in_tz("UTC")?.date();
    let mut filled = Vec::new();

    while cursor.date() <= end {
        let key = cursor.format("%Y-%m-%d");
        filled.push(by_day.remove(&key).unwrap_or(DayUsage {
            day: key,
            totals: Totals::default(),
        }));
        cursor = cursor.plus(1.days());
    }

    Ok(filled)
}

async fn count_conversations(condition: &Condition) -> laravel::Result<i64> {
    Ok(db::table(RUNS)
        .filter(condition.clone())
        .select([db::raw!(CONVERSATION_COUNT_SQL)])
        .get::<CountRow>()
        .await?
        .into_iter()
        .next()
        .map(|row| row.total)
        .unwrap_or(0))
}

async fn distinct_values(condition: &Condition, column: &'static str) -> laravel::Result<Vec<String>> {
    Ok(db::table(RUNS)
        .filter(condition.clone())
        .filter(col(column).is_not_null())
        .select([col(column).alias("value")])
        .distinct()
        .order_by("value")
        .get::<ValueRow>()
        .await?
        .into_iter()
        .map(|row| row.value)
        .filter(|value| !value.is_empty())
        .collect())
}

async fn distinct_runners(condition: &Condition) -> laravel::Result<Vec<Option<Uuid>>> {
    Ok(db::table(RUNS)
        .filter(condition.clone())
        .select(["user_id"])
        .distinct()
        .get::<RunnerRow>()
        .await?
        .into_iter()
        .map(|row| row.user_id)
        .collect())
}

async fn measure(condition: &Condition) -> laravel::Result<Metrics> {
    let (overall, models, outcomes, failures, tools) = task::try_join!(
        grouped(condition, None, None, "1"),
        grouped(condition, Some("provider"), Some("model"), "count(*) desc, 1, 2"),
        count_by(condition, "status"),
        count_by(condition, "failure_kind"),
        tools(condition),
    )?;

    let overall = overall.into_iter().next().unwrap_or_default();
    let totals = overall.totals();

    let models = models
        .into_iter()
        .map(|group| ModelUsage {
            totals: group.totals(),
            provider: group.key.unwrap_or_default(),
            model: group.detail,
        })
        .collect();

    Ok(Metrics {
        runs_per_conversation: ratio(totals.runs, totals.conversations),
        per_conversation: averages(&totals, totals.conversations),
        per_run: averages(&totals, totals.runs),
        outcomes,
        failures,
        truncations: Truncations {
            step_limit: overall.step_limited,
            output_limit: overall.output_limited,
        },
        duration: Latency {
            avg_ms: overall.avg_duration_ms,
            p95_ms: overall.p95_duration_ms,
        },
        time_to_first_token: Latency {
            avg_ms: overall.avg_first_token_ms,
            p95_ms: overall.p95_first_token_ms,
        },
        models,
        tools,
        totals,
    })
}

#[derive(Default, db::FromRow)]
struct Group {
    key: Option<String>,
    detail: Option<String>,
    conversations: i64,
    runs: i64,
    active_users: i64,
    model_calls: i64,
    tool_calls: i64,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    reasoning_tokens: i64,
    prompt_chars: i64,
    output_chars: i64,
    step_limited: i64,
    output_limited: i64,
    avg_duration_ms: Option<f64>,
    p95_duration_ms: Option<f64>,
    avg_first_token_ms: Option<f64>,
    p95_first_token_ms: Option<f64>,
}

impl Group {
    fn totals(&self) -> Totals {
        Totals {
            conversations: self.conversations,
            runs: self.runs,
            active_users: self.active_users,
            model_calls: self.model_calls,
            tool_calls: self.tool_calls,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            reasoning_tokens: self.reasoning_tokens,
            prompt_chars: self.prompt_chars,
            output_chars: self.output_chars,
        }
    }
}

/// Aggregate the matching runs by one or two SQL expressions.
async fn grouped(
    condition: &Condition,
    key: Option<&'static str>,
    detail: Option<&'static str>,
    order: &'static str,
) -> laravel::Result<Vec<Group>> {
    let mut columns = vec![
        format!("{} as key", key.unwrap_or("null::text")),
        format!("{} as detail", detail.unwrap_or("null::text")),
        format!("count(distinct {CONVERSATION_KEY}) as conversations"),
        "count(*) as runs".to_owned(),
        "count(distinct user_id) as active_users".to_owned(),
        "count(*) filter (where stopped_by = 'max_steps') as step_limited".to_owned(),
        "count(*) filter (where finish_reason = 'length') as output_limited".to_owned(),
        latency("duration_ms", "duration_ms"),
        latency("time_to_first_token_ms", "first_token_ms"),
    ];
    columns.extend(
        SUMMED
            .iter()
            .map(|column| format!("coalesce(sum({column}), 0)::bigint as {column}")),
    );

    db::table(RUNS)
        .filter(condition.clone())
        .select([db::raw!(AssertSqlSafe(columns.join(", ")))])
        // PostgreSQL refuses to group by a constant...
        .when(key.is_some(), |query| query.group_by([db::raw!("1")]))
        .when(detail.is_some(), |query| query.group_by([db::raw!("2")]))
        .order_by(db::raw!(AssertSqlSafe(order)))
        .get()
        .await
}

fn latency(column: &str, name: &str) -> String {
    format!(
        "avg({column})::float8 as avg_{name}, \
         percentile_cont(0.95) within group (order by {column}) as p95_{name}"
    )
}

async fn count_by<K: Ord>(condition: &Condition, column: &'static str) -> laravel::Result<BTreeMap<K, i64>>
where
    (K, i64): db::FromRow,
{
    Ok(db::table(RUNS)
        .filter(condition.clone())
        .filter(col(column).is_not_null())
        .select((column, col("*").count()))
        .group_by([column])
        .get::<(K, i64)>()
        .await?
        .into_iter()
        .collect())
}

async fn tools(condition: &Condition) -> laravel::Result<Vec<ToolUsage>> {
    let runs = db::table(RUNS).select(["id"]).filter(condition.clone());
    let columns = format!(
        "tool, count(*) as calls, \
         count(*) filter (where status = 'completed') as completed, \
         count(*) filter (where status = 'failed') as failed, \
         count(*) filter (where status = 'skipped') as skipped, \
         count(*) filter (where status = 'abandoned') as abandoned, {}",
        latency("duration_ms", "ms")
    );

    db::table(TOOL_CALLS)
        .filter(col("run_id").is_in(runs))
        .select([db::raw!(AssertSqlSafe(columns))])
        .group_by(["tool"])
        .order_by(db::raw!("count(*) desc, tool"))
        .get()
        .await
}

fn averages(totals: &Totals, over: i64) -> Averages {
    Averages {
        model_calls: ratio(totals.model_calls, over),
        tool_calls: ratio(totals.tool_calls, over),
        input_tokens: ratio(totals.input_tokens, over),
        output_tokens: ratio(totals.output_tokens, over),
        prompt_chars: ratio(totals.prompt_chars, over),
        output_chars: ratio(totals.output_chars, over),
    }
}

fn ratio(total: i64, over: i64) -> f64 {
    if over == 0 { 0.0 } else { total as f64 / over as f64 }
}

/// One conversation in the metrics list.
#[derive(Clone, Debug, PartialEq, Eq, db::FromRow)]
pub struct ConversationRow {
    pub id: String,
    pub user_id: Option<Uuid>,
    pub model: Option<String>,
    pub runs: i64,
    pub tools: i64,
    pub tokens: i64,
    pub duration_ms: i64,
    pub last_run_at: Timestamp,
}

/// Filter chip values for a time window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterOptions {
    pub providers: Vec<String>,
    pub models: Vec<String>,
    pub user_ids: Vec<Uuid>,
    pub has_terminal: bool,
}

#[derive(db::FromRow)]
struct CountRow {
    total: i64,
}

#[derive(db::FromRow)]
struct ValueRow {
    value: String,
}

#[derive(db::FromRow)]
struct RunnerRow {
    user_id: Option<Uuid>,
}
