//! Metrics for each Assistant run, without conversation content. They go to the database and to spans.

use std::future::ready;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use laravel::ai::{
    Event, FinishReason, Middleware, Next, PendingPrompt, PendingStep, Step, StepResponse, StepResult, StoppedBy,
    Stream, ToolCall, ToolResult, Usage,
};
use laravel::model::{create, row, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::{db, task};
use tokio::sync::oneshot;
use tracing::Span;
use tracing::field::Empty;

use super::failure::{FailureKind, RunFailure};
use super::{AssistantAgent, Identity, RUN_TIMEOUT_MINUTES};
use crate::models::{AssistantRun, AssistantRunStatus, AssistantToolCall, AssistantToolStatus};

const UNKNOWN_TOOL: &str = "unknown";

/// Collects one run's metrics.
///
/// Dropping it before [`finish`](Self::finish) records the run as disconnected, unless the recorder
/// already saw an outcome.
#[must_use]
pub struct Recorder {
    shared: Arc<Shared>,
    ending: Option<oneshot::Sender<Ending>>,
}

impl Recorder {
    /// Start recording a run. The returned stream yields the same events as `prompt.stream()`.
    pub async fn start(
        run_id: Uuid,
        owner: &Identity,
        conversation_id: Option<&str>,
        provider: &str,
        prompt_text: &str,
        prompt: PendingPrompt<AssistantAgent>,
    ) -> (Self, Stream<String>) {
        let origin = Origin {
            run_id,
            user_id: owner.user_id(),
            provider: provider.to_owned(),
            prompt_chars: chars(prompt_text),
            created_at: laravel::now().timestamp(),
        };
        // Only the web console stops a run from another request, and that request needs a row to mark...
        let storage = match origin.user_id {
            Some(_) => match origin.insert(conversation_id).await {
                Ok(_) => Storage::Inserted,
                Err(error) => {
                    warn_unsaved(run_id, &error);
                    Storage::Skipped
                }
            },
            None => Storage::Deferred,
        };

        let span = run_span(run_id, owner.user_id(), provider, chars(prompt_text));
        let shared = Arc::new(Shared {
            origin,
            started: Instant::now(),
            storage,
            span,
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            state: Mutex::new(State {
                conversation_id: conversation_id.map(str::to_owned),
                ..State::default()
            }),
        });

        let (ending, ended) = oneshot::channel();
        // The watcher owns the final write, so a client leaving mid-write can't cancel it...
        let watching = task::background(watch(Arc::clone(&shared), ended));
        let ending = match watching {
            Ok(()) => Some(ending),
            Err(error) => {
                warn_unsaved(run_id, &error);
                None
            }
        };

        let prompt = attach(prompt, &shared);
        let stream = shared.span.in_scope(|| prompt.stream());

        (Self { shared, ending }, stream)
    }

    /// Measure one stream event without keeping its text.
    pub fn observe(&self, event: &laravel::Result<Event<String>>) {
        let elapsed = self.shared.started.elapsed();
        let mut state = self.shared.state();

        match event {
            Ok(Event::StreamStart { conversation_id, .. }) => {
                if conversation_id.is_some() {
                    state.conversation_id.clone_from(conversation_id);
                }
            }
            Ok(Event::TextDelta { delta, .. }) => {
                state.first_token.get_or_insert(elapsed);
                state.output_chars += chars(delta);
            }
            Ok(Event::ReasoningDelta { .. } | Event::ToolInputStart { .. } | Event::ToolCall(_)) => {
                state.first_token.get_or_insert(elapsed);
            }
            Ok(Event::Finished(response)) => {
                if response.conversation_id.is_some() {
                    state.conversation_id.clone_from(&response.conversation_id);
                }
                state.stopped_by = Some(response.stopped_by);
                state.finish_reason = Some(response.finish_reason);
                state.end(elapsed, Outcome::Completed);
            }
            Ok(_) => {}
            Err(error) => state.end(elapsed, Outcome::failed(&self.shared.origin.provider, error, elapsed)),
        }
    }

    /// Mark the run failed because its stream closed without a final event.
    pub fn ended_early(&self) {
        let elapsed = self.shared.started.elapsed();
        self.shared.state().end(
            elapsed,
            Outcome::Failed {
                kind: FailureKind::Other,
                status: None,
            },
        );
    }

    pub fn stopped(&self) {
        let elapsed = self.shared.started.elapsed();
        self.shared.state().end(elapsed, Outcome::Stopped);
    }

    /// Set the conversation a run created when its stream never reported it.
    pub fn in_conversation(&self, conversation_id: &str) {
        self.shared.state().conversation_id = Some(conversation_id.to_owned());
    }

    /// Save the run and wait until it is written.
    pub async fn finish(mut self) {
        let elapsed = self.shared.started.elapsed();
        self.shared.state().end(elapsed, Outcome::Disconnected);

        let Some(ending) = self.ending.take() else {
            save(&self.shared).await;
            return;
        };

        let (saved, done) = oneshot::channel();
        // Either channel closing means shutdown cut the watcher off...
        if ending.send(saved).is_ok() {
            let _ = done.await;
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let elapsed = self.shared.started.elapsed();
        self.shared.state().end(elapsed, Outcome::Disconnected);
    }
}

/// Record that the owner asked to stop a run, before or after the run's end is saved.
pub async fn request_stop(conversation_id: &str, run_id: Uuid) {
    let marked = db::transaction(async |_| {
        let run = AssistantRun::query()
            .filter(AssistantRun::id.eq(run_id) & AssistantRun::conversation_id.eq(conversation_id))
            .lock_for_update()
            .first()
            .await?;

        if let Some(mut run) = run {
            let status = match run.status {
                AssistantRunStatus::Disconnected => AssistantRunStatus::Stopped,
                status => status,
            };
            update!(run {
                stop_requested: true,
                status
            })
            .await?;
        }

        Ok::<(), laravel::Error>(())
    })
    .await;

    if let Err(error) = marked {
        warn_unsaved(run_id, &error);
    }
}

/// Signals the caller once the run is saved.
type Ending = oneshot::Sender<()>;

async fn watch(shared: Arc<Shared>, ended: oneshot::Receiver<Ending>) -> laravel::Result<()> {
    let ending = ended.await.ok();
    save(&shared).await;

    if let Some(saved) = ending {
        // The caller may have left during the save...
        let _ = saved.send(());
    }

    Ok(())
}

async fn save(shared: &Shared) {
    let mut summary = shared.summarize();

    match summary.save(&shared.origin, shared.storage).await {
        Ok(AssistantRunStatus::Stopped) => summary.outcome = Outcome::Stopped,
        Ok(_) => {}
        Err(error) => warn_unsaved(shared.origin.run_id, &error),
    }

    summary.record(&shared.span);
}

fn warn_unsaved(run_id: Uuid, error: &laravel::Error) {
    tracing::warn!(assistant.run.id = %run_id, error = %format_args!("{error:#}"), "Assistant metrics were not saved");
}

/// What is known about a run before it starts.
struct Origin {
    run_id: Uuid,
    user_id: Option<Uuid>,
    provider: String,
    prompt_chars: i64,
    created_at: Timestamp,
}

impl Origin {
    async fn insert(&self, conversation_id: Option<&str>) -> laravel::Result<AssistantRun> {
        create!(AssistantRun {
            id: self.run_id,
            conversation_id,
            user_id: self.user_id,
            provider: self.provider.as_str(),
            prompt_chars: self.prompt_chars,
            created_at: self.created_at,
        })
        .await
    }
}

#[derive(Clone, Copy)]
enum Storage {
    Inserted,
    Deferred,
    Skipped,
}

fn attach(prompt: PendingPrompt<AssistantAgent>, shared: &Arc<Shared>) -> PendingPrompt<AssistantAgent> {
    let (start, step_start, step_finish, tool_start, tool_finish) = (
        Arc::clone(shared),
        Arc::clone(shared),
        Arc::clone(shared),
        Arc::clone(shared),
        Arc::clone(shared),
    );

    prompt
        .on_start(move |_, _, model| {
            start.state().model = Some(model.to_owned());
            ready(())
        })
        .on_step_start(move |step| {
            step_start.state().begin_step(step);
            ready(())
        })
        .middleware(UsageCollector(Arc::clone(shared)))
        .on_step_finish(move |step: &Step| {
            step_finish.state().settle_step(step.number);
            ready(())
        })
        .on_tool_start(move |call| {
            tool_start.start_tool(call);
            ready(())
        })
        .on_tool_finish(move |result| {
            tool_finish.finish_tool(result);
            ready(())
        })
}

/// Collects usage as soon as the model answers, before its tools run.
struct UsageCollector(Arc<Shared>);

impl Middleware for UsageCollector {
    async fn handle(&self, step: PendingStep, next: Next) -> laravel::Result<StepResult> {
        let shared = Arc::clone(&self.0);
        let (number, is_final) = (step.number, step.is_final());

        Ok(next
            .run(step)
            .await?
            .on_complete(move |response| shared.state().collect(number, is_final, response)))
    }
}

struct Shared {
    origin: Origin,
    started: Instant,
    storage: Storage,
    span: Span,
    dispatch: tracing::Dispatch,
    state: Mutex<State>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn start_tool(&self, call: &ToolCall) {
        let mut state = self.state();
        let Some(tool) = state
            .open_tools()
            .find(|tool| tool.id == call.id && matches!(tool.phase, Phase::Waiting))
        else {
            return;
        };

        // The SDK runs tools on a task of its own, which may not share this subscriber...
        let span = tracing::dispatcher::with_default(&self.dispatch, || {
            tracing::info_span!(
                parent: &self.span,
                "assistant.tool",
                gen_ai.tool.name = tool.name.as_str(),
                assistant.tool.status = Empty,
                assistant.duration_ms = Empty,
                otel.status_code = Empty,
            )
        });
        tool.phase = Phase::Running {
            started: Instant::now(),
            span,
        };
    }

    fn finish_tool(&self, result: &ToolResult) {
        let mut state = self.state();
        let Some(tool) = state.open_tools().find(|tool| tool.id == result.id) else {
            return;
        };

        tool.close(if result.is_ok() {
            AssistantToolStatus::Completed
        } else {
            AssistantToolStatus::Failed
        });
    }

    fn summarize(&self) -> Summary {
        let mut state = self.state();
        let (elapsed, outcome) = state
            .ended
            .unwrap_or_else(|| (self.started.elapsed(), Outcome::Disconnected));
        let unstarted = match outcome {
            Outcome::Completed | Outcome::Failed { .. } => AssistantToolStatus::Skipped,
            Outcome::Stopped | Outcome::Disconnected => AssistantToolStatus::Abandoned,
        };

        let tools = std::mem::take(&mut state.tools)
            .into_iter()
            .map(|tool| tool.settle(unstarted))
            .collect();

        Summary {
            conversation_id: state.conversation_id.take(),
            model: state.model.take(),
            outcome,
            stopped_by: state.stopped_by,
            finish_reason: state.finish_reason,
            model_calls: state.model_calls,
            usage: std::mem::take(&mut state.usage),
            output_chars: state.output_chars,
            duration_ms: millis(elapsed),
            time_to_first_token_ms: state.first_token.map(millis),
            tools,
        }
    }
}

#[derive(Clone, Copy)]
enum Outcome {
    Completed,
    Failed { kind: FailureKind, status: Option<u16> },
    Stopped,
    Disconnected,
}

impl Outcome {
    fn failed(provider: &str, error: &laravel::Error, elapsed: Duration) -> Self {
        let failure = RunFailure::from_provider(provider, error);
        let status = failure.as_ref().and_then(|failure| failure.status);
        let mut kind = failure.map_or(FailureKind::Other, |failure| failure.kind);

        // The SDK reports its own deadline as an untyped error...
        let limit = Duration::from_secs(RUN_TIMEOUT_MINUTES.unsigned_abs() * 60);
        if kind == FailureKind::Other && elapsed >= limit {
            kind = FailureKind::TimedOut;
        }

        Self::Failed { kind, status }
    }

    fn status(self) -> AssistantRunStatus {
        match self {
            Self::Completed => AssistantRunStatus::Completed,
            Self::Failed { .. } => AssistantRunStatus::Failed,
            Self::Stopped => AssistantRunStatus::Stopped,
            Self::Disconnected => AssistantRunStatus::Disconnected,
        }
    }

    fn failure(self) -> (Option<FailureKind>, Option<i32>) {
        match self {
            Self::Failed { kind, status } => (Some(kind), status.map(i32::from)),
            Self::Completed | Self::Stopped | Self::Disconnected => (None, None),
        }
    }
}

#[derive(Default)]
struct State {
    conversation_id: Option<String>,
    model: Option<String>,
    known_tools: Vec<String>,
    model_calls: i64,
    usage: Usage,
    tools: Vec<Tool>,
    first_token: Option<Duration>,
    output_chars: i64,
    stopped_by: Option<StoppedBy>,
    finish_reason: Option<FinishReason>,
    ended: Option<(Duration, Outcome)>,
}

impl State {
    fn end(&mut self, elapsed: Duration, outcome: Outcome) {
        self.ended.get_or_insert((elapsed, outcome));
    }

    fn begin_step(&mut self, step: &PendingStep) {
        self.model_calls += 1;
        if self.known_tools.is_empty() {
            self.known_tools = step.tools.iter().map(|tool| tool.name().to_owned()).collect();
        }
    }

    fn collect(&mut self, step: usize, is_final: bool, response: &StepResponse) {
        self.usage = self.usage.merge(&response.usage);
        self.model = Some(response.model.clone());
        self.finish_reason = Some(response.finish_reason);

        for call in &response.tool_calls {
            // A model can invent a tool name that quotes the prompt...
            let known = self.known_tools.iter().find(|name| **name == call.name);
            self.tools.push(Tool {
                id: call.id.clone(),
                step,
                name: known.map_or(UNKNOWN_TOOL, String::as_str).to_owned(),
                phase: if known.is_none() || is_final {
                    Phase::Closed {
                        status: AssistantToolStatus::Skipped,
                        duration_ms: None,
                    }
                } else {
                    Phase::Waiting
                },
            });
        }
    }

    fn open_tools(&mut self) -> impl Iterator<Item = &mut Tool> {
        self.tools
            .iter_mut()
            .rev()
            .filter(|tool| !matches!(tool.phase, Phase::Closed { .. }))
    }

    fn settle_step(&mut self, step: usize) {
        for tool in self.open_tools().filter(|tool| tool.step == step) {
            tool.close(AssistantToolStatus::Skipped);
        }
    }
}

struct Tool {
    id: String,
    step: usize,
    name: String,
    phase: Phase,
}

enum Phase {
    Waiting,
    Running {
        started: Instant,
        span: Span,
    },
    Closed {
        status: AssistantToolStatus,
        duration_ms: Option<i64>,
    },
}

impl Phase {
    fn close(self, status: AssistantToolStatus) -> (AssistantToolStatus, Option<i64>) {
        match self {
            Self::Waiting => (status, None),
            Self::Running { started, span } => {
                let duration_ms = millis(started.elapsed());
                span.record("assistant.tool.status", status.as_str());
                span.record("assistant.duration_ms", duration_ms);
                if status == AssistantToolStatus::Failed {
                    span.record("otel.status_code", "error");
                }
                (status, Some(duration_ms))
            }
            Self::Closed { status, duration_ms } => (status, duration_ms),
        }
    }
}

impl Tool {
    fn close(&mut self, status: AssistantToolStatus) {
        let (status, duration_ms) = std::mem::replace(&mut self.phase, Phase::Waiting).close(status);
        self.phase = Phase::Closed { status, duration_ms };
    }

    fn settle(self, unstarted: AssistantToolStatus) -> ClosedTool {
        let fallback = if matches!(self.phase, Phase::Running { .. }) {
            AssistantToolStatus::Abandoned
        } else {
            unstarted
        };
        let (status, duration_ms) = self.phase.close(fallback);

        ClosedTool {
            name: self.name,
            status,
            duration_ms,
        }
    }
}

struct ClosedTool {
    name: String,
    status: AssistantToolStatus,
    duration_ms: Option<i64>,
}

struct Summary {
    conversation_id: Option<String>,
    model: Option<String>,
    outcome: Outcome,
    stopped_by: Option<StoppedBy>,
    finish_reason: Option<FinishReason>,
    model_calls: i64,
    usage: Usage,
    output_chars: i64,
    duration_ms: i64,
    time_to_first_token_ms: Option<i64>,
    tools: Vec<ClosedTool>,
}

impl Summary {
    fn tool_calls(&self) -> i64 {
        i64::try_from(self.tools.len()).unwrap_or(i64::MAX)
    }

    /// Write the run and return the status it was saved with.
    async fn save(&self, origin: &Origin, storage: Storage) -> laravel::Result<AssistantRunStatus> {
        let run_id = origin.run_id;
        let deferred = match storage {
            Storage::Inserted => false,
            Storage::Deferred => true,
            Storage::Skipped => return Ok(self.outcome.status()),
        };

        db::transaction(async |_| {
            let mut run = if deferred {
                origin.insert(None).await?
            } else {
                AssistantRun::query()
                    .filter(AssistantRun::id.eq(run_id))
                    .lock_for_update()
                    .first_or_fail()
                    .await?
            };

            let status = match self.outcome.status() {
                AssistantRunStatus::Disconnected if run.stop_requested => AssistantRunStatus::Stopped,
                status => status,
            };
            let (failure_kind, failure_status) = self.outcome.failure();
            let stop_requested = run.stop_requested || status == AssistantRunStatus::Stopped;

            update!(run {
                conversation_id: self.conversation_id.as_deref(),
                model: self.model.as_deref(),
                status,
                stop_requested,
                failure_kind,
                failure_status,
                stopped_by: self.stopped_by.map(stopped_by_name),
                finish_reason: self.finish_reason.map(finish_reason_name),
                model_calls: self.model_calls,
                tool_calls: self.tool_calls(),
                input_tokens: count(self.usage.input_tokens),
                output_tokens: count(self.usage.output_tokens),
                cache_read_tokens: self.usage.cache_read_input_tokens.map(count),
                cache_write_tokens: self.usage.cache_write_input_tokens.map(count),
                reasoning_tokens: self.usage.reasoning_tokens.map(count),
                output_chars: self.output_chars,
                duration_ms: Some(self.duration_ms),
                time_to_first_token_ms: self.time_to_first_token_ms,
            })
            .await?;

            if !self.tools.is_empty() {
                let rows = self.tools.iter().map(|tool| {
                    row!(AssistantToolCall {
                        run_id,
                        tool: tool.name.as_str(),
                        status: tool.status,
                        duration_ms: tool.duration_ms,
                    })
                });
                AssistantToolCall::insert(rows).await?;
            }

            Ok(status)
        })
        .await
    }

    fn record(&self, span: &Span) {
        let (failure_kind, failure_status) = self.outcome.failure();

        span.record("gen_ai.conversation.id", self.conversation_id.as_deref());
        span.record("gen_ai.request.model", self.model.as_deref());
        span.record("gen_ai.usage.input_tokens", count(self.usage.input_tokens));
        span.record("gen_ai.usage.output_tokens", count(self.usage.output_tokens));
        span.record(
            "assistant.cache_read_tokens",
            self.usage.cache_read_input_tokens.map(count),
        );
        span.record(
            "assistant.cache_write_tokens",
            self.usage.cache_write_input_tokens.map(count),
        );
        span.record("assistant.reasoning_tokens", self.usage.reasoning_tokens.map(count));
        span.record("assistant.status", self.outcome.status().as_str());
        span.record("assistant.stopped_by", self.stopped_by.map(stopped_by_name));
        span.record("assistant.finish_reason", self.finish_reason.map(finish_reason_name));
        span.record("assistant.model_calls", self.model_calls);
        span.record("assistant.tool_calls", self.tool_calls());
        span.record("assistant.output_chars", self.output_chars);
        span.record("assistant.duration_ms", self.duration_ms);
        span.record("assistant.time_to_first_token_ms", self.time_to_first_token_ms);
        span.record("assistant.failure_status", failure_status);

        if let Some(kind) = failure_kind {
            span.record("error.type", kind.as_str());
            span.record("otel.status_code", "error");
        }
    }
}

fn run_span(run_id: Uuid, user_id: Option<Uuid>, provider: &str, prompt_chars: i64) -> Span {
    tracing::info_span!(
        "assistant.run",
        assistant.run.id = %run_id,
        user.id = user_id.map(tracing::field::display),
        gen_ai.provider.name = provider,
        assistant.prompt_chars = prompt_chars,
        gen_ai.conversation.id = Empty,
        gen_ai.request.model = Empty,
        gen_ai.usage.input_tokens = Empty,
        gen_ai.usage.output_tokens = Empty,
        assistant.cache_read_tokens = Empty,
        assistant.cache_write_tokens = Empty,
        assistant.reasoning_tokens = Empty,
        assistant.status = Empty,
        assistant.stopped_by = Empty,
        assistant.finish_reason = Empty,
        assistant.model_calls = Empty,
        assistant.tool_calls = Empty,
        assistant.output_chars = Empty,
        assistant.duration_ms = Empty,
        assistant.time_to_first_token_ms = Empty,
        assistant.failure_status = Empty,
        error.type = Empty,
        otel.status_code = Empty,
    )
}

fn stopped_by_name(stopped_by: StoppedBy) -> &'static str {
    match stopped_by {
        StoppedBy::Model => "model",
        StoppedBy::StopCondition => "stop_condition",
        StoppedBy::MaxSteps => "max_steps",
        StoppedBy::Approval => "approval",
        StoppedBy::ToolWithoutExecute => "tool_without_execute",
        StoppedBy::Middleware => "middleware",
    }
}

fn finish_reason_name(reason: FinishReason) -> &'static str {
    match reason {
        FinishReason::Stop => "stop",
        FinishReason::ToolCalls => "tool_calls",
        FinishReason::Length => "length",
        FinishReason::ContentFilter => "content_filter",
        FinishReason::Continue => "continue",
        FinishReason::Error => "error",
        FinishReason::Cancelled => "cancelled",
        FinishReason::Unknown => "unknown",
    }
}

fn chars(text: &str) -> i64 {
    i64::try_from(text.chars().count()).unwrap_or(i64::MAX)
}

fn count(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
