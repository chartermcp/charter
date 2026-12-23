//! Rebuilds the activity trail of a conversation from its stored SDK messages.
//!
//! The SDK stores one row per message: the user's prompt, then an assistant row for each step and a
//! tool row with that step's results. A run is everything between two user rows.

use laravel::ai::{ContentPart, ToolOutput, ToolResult};
use laravel::db;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

const UNFINISHED: &str = "This tool call did not finish.";

/// The status given to a prompt's row when its owner stops the run it started.
pub const STOPPED: &str = "stopped";

#[derive(Clone, Debug, db::FromRow)]
pub struct StoredMessage {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub status: String,
    pub payload: String,
    pub created_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Completed,
    AwaitingApproval,
    Stopped,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    Running,
    Completed,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    Reasoning {
        id: String,
        text: String,
    },
    Tool {
        id: String,
        name: String,
        arguments: Value,
        state: ToolState,
        result: Option<Value>,
        error: Option<String>,
    },
}

impl Step {
    pub fn call(id: String, name: String, arguments: Value) -> Self {
        Self::Tool {
            id,
            name,
            arguments,
            state: ToolState::Running,
            result: None,
            error: None,
        }
    }

    /// A finished tool step. The SDK already replaces unexpected tool errors with fixed text, so a
    /// failed output is safe to show.
    pub fn finished(result: ToolResult) -> Self {
        let failed = !result.is_ok();
        let error = failed.then(|| result.output.as_text());

        Self::Tool {
            id: result.id,
            name: result.name,
            arguments: result.arguments,
            state: if failed {
                ToolState::Failed
            } else {
                ToolState::Completed
            },
            result: (!failed).then(|| output_value(result.output)),
            error,
        }
    }

    pub fn is_running_tool(&self, call_id: &str) -> bool {
        matches!(self, Self::Tool { id, state: ToolState::Running, .. } if id == call_id)
    }

    /// Close a call that never got a result.
    pub fn abandon(&mut self) {
        if let Self::Tool { state, error, .. } = self
            && *state == ToolState::Running
        {
            *state = ToolState::Failed;
            *error = Some(UNFINISHED.to_owned());
        }
    }

    /// Close a call that its reader stopped, including one `unanswered_results` already answered.
    pub fn stop(&mut self) {
        if let Self::Tool { state, error, .. } = self
            && (*state == ToolState::Running || error.as_deref() == Some(UNFINISHED))
        {
            *state = ToolState::Stopped;
            *error = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    pub id: String,
    pub role: Speaker,
    pub content: String,
    pub status: RunStatus,
    pub duration_ms: Option<i64>,
    pub steps: Vec<Step>,
}

fn output_value(output: ToolOutput) -> Value {
    match output {
        ToolOutput::Json(value) => value,
        other => Value::String(other.as_text()),
    }
}

/// The parts of a stored payload this version understands, or `None` when it isn't an SDK message.
fn parts(payload: &str) -> Option<Vec<ContentPart>> {
    let payload: Value = serde_json::from_str(payload).ok()?;

    Some(
        payload
            .get("content")?
            .as_array()?
            .iter()
            .filter_map(|part| serde_json::from_value(part.clone()).ok())
            .collect(),
    )
}

/// One prompt's assistant and tool rows, collected into a single message.
#[derive(Default)]
struct Run {
    asked: Option<(i64, Timestamp)>,
    last_reply: Option<(i64, Timestamp)>,
    answer: Option<String>,
    awaiting_approval: bool,
    stopped: bool,
    steps: Vec<Step>,
}

impl Run {
    fn push(&mut self, row: StoredMessage) {
        let parts = parts(&row.payload);

        if row.role == "tool" {
            for part in parts.into_iter().flatten() {
                if let ContentPart::ToolResult(result) = part {
                    self.finish_call(result);
                }
            }
            return;
        }

        self.last_reply = Some((row.id, row.created_at));
        self.awaiting_approval = row.status == "awaiting_approval";

        let mut calls = false;

        for (index, part) in parts.into_iter().flatten().enumerate() {
            match part {
                ContentPart::Reasoning { text, .. } if !text.trim().is_empty() => self.steps.push(Step::Reasoning {
                    id: format!("{}-{index}", row.id),
                    text,
                }),
                ContentPart::ToolCall(call) => {
                    calls = true;
                    self.steps.push(Step::call(call.id, call.name, call.arguments));
                }
                _ => {}
            }
        }

        // Text beside a tool call is interim. The answer is the reply that asks for nothing more.
        self.answer = (!calls).then_some(row.content);
    }

    fn finish_call(&mut self, result: ToolResult) {
        let open = self.steps.iter_mut().find(|step| step.is_running_tool(&result.id));

        match open {
            Some(step) => *step = Step::finished(result),
            None => self.steps.push(Step::finished(result)),
        }
    }

    fn into_message(mut self) -> Option<ConversationMessage> {
        let id = match (self.last_reply, self.asked) {
            (Some((id, _)), _) => id.to_string(),
            (None, Some((id, _))) => format!("{id}-reply"),
            (None, None) => return None,
        };

        let status = if self.awaiting_approval {
            RunStatus::AwaitingApproval
        } else if self.answer.is_some() {
            RunStatus::Completed
        } else if self.stopped {
            RunStatus::Stopped
        } else {
            RunStatus::Failed
        };

        match status {
            RunStatus::AwaitingApproval => {}
            RunStatus::Stopped => self.steps.iter_mut().for_each(Step::stop),
            RunStatus::Completed | RunStatus::Failed => self.steps.iter_mut().for_each(Step::abandon),
        }

        let duration_ms = match (status, self.asked, self.last_reply) {
            (RunStatus::Completed, Some((_, asked)), Some((_, replied))) => {
                Some(replied.as_millisecond() - asked.as_millisecond()).filter(|elapsed| *elapsed >= 0)
            }
            _ => None,
        };

        Some(ConversationMessage {
            id,
            role: Speaker::Assistant,
            content: self.answer.unwrap_or_default(),
            status,
            duration_ms,
            steps: self.steps,
        })
    }
}

/// Turn stored rows, oldest first, into the messages a reader sees.
///
/// The SDK records no failure, so a run without a final reply counts as failed unless its owner
/// stopped it. That covers runs that timed out, lost their connection or were rejected by the
/// provider.
pub fn messages(rows: Vec<StoredMessage>) -> Vec<ConversationMessage> {
    let mut messages = Vec::with_capacity(rows.len());
    let mut run = Run::default();

    for row in rows {
        match row.role.as_str() {
            "user" => {
                messages.extend(std::mem::take(&mut run).into_message());
                run.asked = Some((row.id, row.created_at));
                run.stopped = row.status == STOPPED;
                messages.push(ConversationMessage {
                    id: row.id.to_string(),
                    role: Speaker::User,
                    content: row.content,
                    status: RunStatus::Completed,
                    duration_ms: None,
                    steps: Vec::new(),
                });
            }
            "assistant" | "tool" => run.push(row),
            _ => {}
        }
    }

    messages.extend(run.into_message());

    messages
}

/// Failed results for the calls in the last stored step that never got one.
///
/// A run stopped between a call and its result leaves history that asks for an answer it never
/// receives, so these results close it before the conversation continues.
pub fn unanswered_results(rows: &[StoredMessage]) -> Vec<ToolResult> {
    let Some(last) = rows.iter().rposition(|row| row.role == "assistant") else {
        return Vec::new();
    };

    if rows[last].status == "awaiting_approval" {
        return Vec::new();
    }

    let answered = rows[last + 1..]
        .iter()
        .filter_map(|row| parts(&row.payload))
        .flatten()
        .filter_map(|part| match part {
            ContentPart::ToolResult(result) => Some(result.id),
            _ => None,
        })
        .collect::<Vec<_>>();

    parts(&rows[last].payload)
        .into_iter()
        .flatten()
        .filter_map(|part| match part {
            ContentPart::ToolCall(call) if !answered.contains(&call.id) => Some(ToolResult {
                id: call.id,
                name: call.name,
                arguments: call.arguments,
                output: ToolOutput::text(UNFINISHED),
                result_id: call.result_id,
                failed: true,
                denied: false,
            }),
            _ => None,
        })
        .collect()
}
