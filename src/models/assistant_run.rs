use laravel::model::{Faker, HasMany, IntoCreate, create, factory, model};
use laravel::prelude::Enum;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::ai::failure::FailureKind;
use crate::models::AssistantToolCall;

/// Whether an Assistant run is still going, or how it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AssistantRunStatus {
    Running,
    Completed,
    Failed,
    Stopped,
    Disconnected,
}

impl AssistantRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Disconnected => "disconnected",
        }
    }
}

/// Metrics for one prompt sent to Assistant, without any content from the conversation.
#[model(table = "_assistant_runs")]
pub struct AssistantRun {
    pub id: Uuid,
    pub conversation_id: Option<String>,
    pub user_id: Option<Uuid>,
    pub provider: String,
    pub model: Option<String>,
    #[default]
    pub status: AssistantRunStatus,
    #[default]
    pub stop_requested: bool,
    pub failure_kind: Option<FailureKind>,
    pub failure_status: Option<i32>,
    pub stopped_by: Option<String>,
    pub finish_reason: Option<String>,
    #[default]
    pub model_calls: i64,
    #[default]
    pub tool_calls: i64,
    #[default]
    pub input_tokens: i64,
    #[default]
    pub output_tokens: i64,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    #[default]
    pub prompt_chars: i64,
    #[default]
    pub output_chars: i64,
    pub duration_ms: Option<i64>,
    pub time_to_first_token_ms: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many(foreign_key = "run_id")]
    pub tool_call_log: HasMany<AssistantToolCall>,
}

#[factory(AssistantRun)]
pub struct AssistantRunFactory;

impl AssistantRunFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<AssistantRun> {
        create!(AssistantRun {
            conversation_id: Some(fake.uuid().to_string()),
            user_id: None::<Uuid>,
            provider: "openai",
            model: Some("gpt-test".to_string()),
            status: AssistantRunStatus::Completed,
            stopped_by: Some("model".to_string()),
            finish_reason: Some("stop".to_string()),
            model_calls: 1,
            tool_calls: 0,
            input_tokens: 100,
            output_tokens: 50,
            prompt_chars: 20,
            output_chars: 200,
            duration_ms: Some(1000),
            time_to_first_token_ms: Some(200),
        })
    }
}
