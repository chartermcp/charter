use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::prelude::Enum;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::AssistantRun;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AssistantToolStatus {
    Completed,
    Failed,
    /// The model asked for the call, but the SDK refused to run it.
    Skipped,
    /// The run ended before the call finished.
    Abandoned,
}

impl AssistantToolStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Abandoned => "abandoned",
        }
    }
}

/// Metrics for one tool call in an Assistant run, without its arguments or result.
#[model(table = "_assistant_tool_calls")]
pub struct AssistantToolCall {
    pub id: Uuid,
    pub run_id: Uuid,
    pub tool: String,
    pub status: AssistantToolStatus,
    pub duration_ms: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to(foreign_key = "run_id")]
    pub run: BelongsTo<AssistantRun>,
}

#[factory(AssistantToolCall)]
pub struct AssistantToolCallFactory;

impl AssistantToolCallFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<AssistantToolCall> {
        create!(AssistantToolCall {
            run_id: Uuid::nil(),
            tool: "list_resources",
            status: AssistantToolStatus::Completed,
            duration_ms: Some(10),
        })
    }
}
