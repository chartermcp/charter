use fastrand::Rng;
use laravel::db::seeder;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::{Uuid, uuid7};
use laravel::time::Timestamp;

use crate::ai::failure::FailureKind;
use crate::models::{AssistantRun, AssistantRunStatus, AssistantToolCall, AssistantToolStatus, User};

const RUN_COUNT: u64 = 48;
const HISTORY_SECONDS: u32 = 90 * 24 * 3600;
const DAY: u32 = 24 * 3600;
const HOUR: u32 = 3600;

/// Runs per conversation. The first groups sit in the 24h, 7d, and 30d windows.
const CONVERSATION_RUNS: [u8; 32] = [
    3, 2, 1, 1, 2, 2, 1, 1, 1, 1, 3, 2, 2, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1,
];
const PROVIDERS: [(&str, &str); 5] = [
    ("openai", "gpt-4.1"),
    ("anthropic", "claude-sonnet-4-5"),
    ("gemini", "gemini-2.5-pro"),
    ("xai", "grok-4"),
    ("ollama", "llama3.2"),
];
const TOOLS: [&str; 4] = ["list_resources", "describe_resource", "list_records", "show_record"];

/// Seed Assistant run and tool-call metrics across the last 90 days.
///
/// Rows keep IDs, counts, and timings only. Conversation ids are left in place after the
/// conversation itself is gone, matching production.
#[seeder]
pub async fn assistant_metrics() -> laravel::Result<()> {
    super::users().await?;

    if AssistantRun::query().count().await? >= RUN_COUNT {
        return Ok(());
    }

    let admin = User::query()
        .filter(User::email.eq(super::users::ADMIN_EMAIL))
        .first_or_fail()
        .await?;
    let others = User::query()
        .filter(User::email.ne(super::users::ADMIN_EMAIL))
        .get()
        .await?;
    if others.is_empty() {
        return Err(laravel::Error::msg("users must be seeded before Assistant metrics"));
    }

    let mut rng = Rng::with_seed(48);
    let mut run_index = 0usize;

    for (conversation_index, run_count) in CONVERSATION_RUNS.iter().copied().enumerate() {
        let conversation_id = uuid7().to_string();
        let terminal = conversation_index % 5 == 4;
        let user_id = if terminal {
            None
        } else if conversation_index % 3 == 0 {
            Some(admin.id)
        } else {
            Some(others[conversation_index % others.len()].id)
        };
        let oldest_age = conversation_age(conversation_index, &mut rng);

        for step in 0..run_count {
            let age = run_age(oldest_age, step, &mut rng);
            insert_run(&mut rng, run_index, &conversation_id, user_id, age).await?;
            run_index += 1;
        }
    }

    Ok(())
}

fn conversation_age(index: usize, rng: &mut Rng) -> u32 {
    match index {
        0..=3 => rng.u32(5 * 60..20 * HOUR),
        4..=9 => rng.u32(DAY + HOUR..7 * DAY),
        10..=17 => rng.u32(7 * DAY + HOUR..30 * DAY),
        _ => rng.u32(30 * DAY + HOUR..=HISTORY_SECONDS),
    }
}

fn run_age(oldest: u32, step: u8, rng: &mut Rng) -> u32 {
    let later = u32::from(step).saturating_mul(rng.u32(3 * 60..40 * 60));
    oldest.saturating_sub(later).max(60)
}

async fn insert_run(
    rng: &mut Rng,
    index: usize,
    conversation_id: &str,
    user_id: Option<Uuid>,
    age_seconds: u32,
) -> laravel::Result<()> {
    let occurred_at = laravel::now().minus(i64::from(age_seconds).seconds()).timestamp();
    let (provider, model) = PROVIDERS[index % PROVIDERS.len()];
    let outcome = outcome_for(index);
    let tools = tools_for(index, outcome);
    let tool_calls = i64::try_from(tools.len()).map_err(|_| laravel::Error::msg("tool count does not fit in i64"))?;
    let model_calls = if tools.is_empty() { 1 } else { tool_calls + 1 };
    let duration_ms = i64::from(rng.u32(800..9_000));
    let first_token_ms = i64::from(rng.u32(120..1_200)).min(duration_ms);

    let run = create!(AssistantRun::factory() {
        conversation_id: Some(conversation_id.to_owned()),
        user_id,
        provider,
        model: Some(model.to_string()),
        status: outcome.status,
        stop_requested: outcome.status == AssistantRunStatus::Stopped,
        failure_kind: outcome.failure_kind,
        failure_status: outcome.failure_status,
        stopped_by: outcome.stopped_by.map(str::to_owned),
        finish_reason: outcome.finish_reason.map(str::to_owned),
        model_calls,
        tool_calls,
        input_tokens: i64::from(rng.u32(80..2_400)),
        output_tokens: i64::from(rng.u32(20..900)),
        cache_read_tokens: cache_tokens(provider, rng),
        cache_write_tokens: cache_tokens(provider, rng),
        reasoning_tokens: reasoning_tokens(provider, rng),
        prompt_chars: i64::from(rng.u32(18..220)),
        output_chars: i64::from(rng.u32(40..2_400)),
        duration_ms: Some(duration_ms),
        time_to_first_token_ms: Some(first_token_ms),
        created_at: occurred_at,
        updated_at: occurred_at,
    })
    .await?;

    for (tool_index, tool) in tools.iter().enumerate() {
        insert_tool(&run, tool, occurred_at, tool_index, rng).await?;
    }

    Ok(())
}

struct ToolSeed {
    name: &'static str,
    status: AssistantToolStatus,
}

fn tools_for(index: usize, outcome: Outcome) -> Vec<ToolSeed> {
    if outcome.failure_kind == Some(FailureKind::RejectedKey) || outcome.failure_kind == Some(FailureKind::NoCredit) {
        return Vec::new();
    }

    let count = match outcome.status {
        AssistantRunStatus::Failed | AssistantRunStatus::Disconnected => 1 + (index % 2),
        AssistantRunStatus::Stopped => 1,
        AssistantRunStatus::Completed | AssistantRunStatus::Running if outcome.stopped_by == Some("max_steps") => 4,
        AssistantRunStatus::Completed | AssistantRunStatus::Running => 1 + (index % 3),
    };

    (0..count)
        .map(|offset| {
            let name = TOOLS[(index + offset) % TOOLS.len()];
            let status = tool_status(outcome, offset, count);
            ToolSeed { name, status }
        })
        .collect()
}

fn tool_status(outcome: Outcome, offset: usize, count: usize) -> AssistantToolStatus {
    let last = offset + 1 == count;
    match outcome.status {
        AssistantRunStatus::Failed if last => AssistantToolStatus::Failed,
        AssistantRunStatus::Stopped | AssistantRunStatus::Disconnected if last => AssistantToolStatus::Abandoned,
        AssistantRunStatus::Completed | AssistantRunStatus::Running
            if outcome.stopped_by == Some("max_steps") && last =>
        {
            AssistantToolStatus::Skipped
        }
        AssistantRunStatus::Completed
        | AssistantRunStatus::Failed
        | AssistantRunStatus::Stopped
        | AssistantRunStatus::Disconnected
        | AssistantRunStatus::Running => AssistantToolStatus::Completed,
    }
}

async fn insert_tool(
    run: &AssistantRun,
    tool: &ToolSeed,
    occurred_at: Timestamp,
    index: usize,
    rng: &mut Rng,
) -> laravel::Result<()> {
    let duration_ms = match tool.status {
        AssistantToolStatus::Skipped | AssistantToolStatus::Abandoned => None,
        AssistantToolStatus::Completed | AssistantToolStatus::Failed => Some(i64::from(rng.u32(8..280))),
    };
    let offset = i64::try_from(index + 1).map_err(|_| laravel::Error::msg("tool index does not fit in i64"))?;
    let created_at = occurred_at.plus(offset.seconds());

    create!(AssistantToolCall::factory() {
        run_id: run.id,
        tool: tool.name,
        status: tool.status,
        duration_ms,
        created_at,
        updated_at: created_at,
    })
    .await?;

    Ok(())
}

#[derive(Clone, Copy)]
struct Outcome {
    status: AssistantRunStatus,
    failure_kind: Option<FailureKind>,
    failure_status: Option<i32>,
    stopped_by: Option<&'static str>,
    finish_reason: Option<&'static str>,
}

fn outcome_for(index: usize) -> Outcome {
    match index % 16 {
        0 => Outcome {
            status: AssistantRunStatus::Failed,
            failure_kind: Some(FailureKind::RateLimited),
            failure_status: Some(429),
            stopped_by: None,
            finish_reason: Some("error"),
        },
        1 => Outcome {
            status: AssistantRunStatus::Failed,
            failure_kind: Some(FailureKind::RejectedKey),
            failure_status: Some(401),
            stopped_by: None,
            finish_reason: Some("error"),
        },
        2 => Outcome {
            status: AssistantRunStatus::Stopped,
            failure_kind: None,
            failure_status: None,
            stopped_by: Some("middleware"),
            finish_reason: Some("cancelled"),
        },
        3 => Outcome {
            status: AssistantRunStatus::Disconnected,
            failure_kind: None,
            failure_status: None,
            stopped_by: None,
            finish_reason: None,
        },
        4 => Outcome {
            status: AssistantRunStatus::Completed,
            failure_kind: None,
            failure_status: None,
            stopped_by: Some("max_steps"),
            finish_reason: Some("tool_calls"),
        },
        5 => Outcome {
            status: AssistantRunStatus::Completed,
            failure_kind: None,
            failure_status: None,
            stopped_by: Some("model"),
            finish_reason: Some("length"),
        },
        6 => Outcome {
            status: AssistantRunStatus::Failed,
            failure_kind: Some(FailureKind::TimedOut),
            failure_status: None,
            stopped_by: None,
            finish_reason: Some("error"),
        },
        _ => Outcome {
            status: AssistantRunStatus::Completed,
            failure_kind: None,
            failure_status: None,
            stopped_by: Some("model"),
            finish_reason: Some("stop"),
        },
    }
}

fn cache_tokens(provider: &str, rng: &mut Rng) -> Option<i64> {
    matches!(provider, "openai" | "anthropic").then(|| i64::from(rng.u32(10..400)))
}

fn reasoning_tokens(provider: &str, rng: &mut Rng) -> Option<i64> {
    (provider == "openai").then(|| i64::from(rng.u32(8..180)))
}
