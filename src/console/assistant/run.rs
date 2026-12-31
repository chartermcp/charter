//! Streams one prompt to the terminal, printing each step as it finishes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use laravel::ai::{Event, Response, Stream};
use laravel::console::{Console, Progress, Signal};
use laravel::stream::StreamExt;
use tokio::sync::watch;

use super::render;
use crate::ai::failure::{FailureKind, RunFailure};
use crate::ai::metrics::Recorder;
use crate::ai::trail::Step;

/// Ctrl-C while a run is active. One trap serves the whole session, because traps last until the
/// command ends.
pub(super) struct Interrupt {
    sender: Arc<watch::Sender<bool>>,
    receiver: watch::Receiver<bool>,
    trapped: bool,
}

impl Interrupt {
    pub(super) fn new() -> Self {
        let (sender, receiver) = watch::channel(false);

        Self {
            sender: Arc::new(sender),
            receiver,
            trapped: false,
        }
    }

    /// Forget an earlier Ctrl-C and start listening for the next one.
    fn arm(&mut self, console: &Console) -> std::io::Result<()> {
        self.sender.send_replace(false);

        if !self.trapped {
            let sender = Arc::clone(&self.sender);
            console.trap(Signal::Interrupt, move |_| {
                sender.send_replace(true);
            })?;
            self.trapped = true;
        }

        Ok(())
    }

    async fn requested(&mut self) {
        // The sender lives as long as `self`, so waiting can't fail.
        let _ = self.receiver.wait_for(|requested| *requested).await;
    }
}

pub(super) enum Outcome {
    Answered {
        text: String,
        conversation_id: Option<String>,
    },
    Stopped,
    Failed,
}

pub(super) struct Finished {
    pub outcome: Outcome,
    pub steps: Vec<Step>,
}

enum Moment {
    Step(usize),
    Answered(Box<Response>),
    Stopped,
    Failed(String),
}

#[derive(Default)]
struct Trail {
    steps: Vec<Step>,
    reasoning: String,
}

impl Trail {
    fn close_reasoning(&mut self) -> Option<usize> {
        let text = std::mem::take(&mut self.reasoning);

        (!text.trim().is_empty()).then(|| {
            self.push(Step::Reasoning {
                id: format!("reasoning-{}", self.steps.len()),
                text,
            })
        })
    }

    fn push(&mut self, step: Step) -> usize {
        self.steps.push(step);
        self.steps.len() - 1
    }

    /// Record one event. Returns the step it finished, if any.
    fn record(&mut self, event: Event, spinner: &mut Progress<'_>) -> Option<usize> {
        match event {
            Event::ReasoningStart { .. } => {
                spinner.message("Thinking…");
                None
            }
            Event::ReasoningDelta { delta, .. } => {
                self.reasoning.push_str(&delta);
                None
            }
            Event::ReasoningEnd { .. } => self.close_reasoning(),
            Event::TextStart { .. } => {
                spinner.message("Writing…");
                None
            }
            Event::ToolCall(call) => {
                spinner.message(format!("{}…", render::tool_label(&call.name, &call.arguments)));
                self.push(Step::call(call.id, call.name, call.arguments));
                None
            }
            Event::ToolResult {
                result,
                preliminary: false,
            } => {
                let open = self.steps.iter().position(|step| step.is_running_tool(&result.id));
                let step = Step::finished(result);

                Some(match open {
                    Some(index) => {
                        self.steps[index] = step;
                        index
                    }
                    None => self.push(step),
                })
            }
            _ => None,
        }
    }

    async fn next(
        &mut self,
        stream: &mut Stream<String>,
        provider: &str,
        recorder: &Recorder,
        interrupt: &mut Interrupt,
        spinner: &mut Progress<'_>,
    ) -> Moment {
        loop {
            let event = tokio::select! {
                biased;
                () = interrupt.requested() => {
                    recorder.stopped();
                    return Moment::Stopped;
                }
                event = stream.next() => event,
            };

            match &event {
                Some(event) => recorder.observe(event),
                None => recorder.ended_early(),
            }

            match event {
                Some(Ok(Event::Finished(response))) => return Moment::Answered(Box::new(response)),
                Some(Ok(event)) => {
                    if let Some(index) = self.record(event, spinner) {
                        return Moment::Step(index);
                    }
                }
                Some(Err(error)) => return Moment::Failed(explain(provider, &error)),
                None => return Moment::Failed("The run ended before it finished.".into()),
            }
        }
    }

    fn finish(mut self, outcome: Outcome) -> Finished {
        self.close_reasoning();
        self.steps.iter_mut().for_each(match outcome {
            Outcome::Stopped => Step::stop,
            Outcome::Answered { .. } | Outcome::Failed => Step::abandon,
        });

        Finished {
            outcome,
            steps: self.steps,
        }
    }
}

/// Stream a run until it answers, fails or Ctrl-C stops it. Dropping the stream cancels the request
/// to the provider.
pub(super) async fn follow(
    console: &mut Console,
    mut stream: Stream<String>,
    provider: &str,
    recorder: &Recorder,
    interrupt: &mut Interrupt,
) -> laravel::Result<Finished> {
    interrupt.arm(console)?;

    let started = Instant::now();
    let mut trail = Trail::default();

    loop {
        let mut spinner = console.spinner("Working…")?;

        match trail
            .next(&mut stream, provider, recorder, interrupt, &mut spinner)
            .await
        {
            Moment::Step(index) => {
                let step = &trail.steps[index];
                spinner.finish(render::headline(step))?;
                if console.is_verbose() {
                    render::details(console, step);
                }
            }
            Moment::Answered(response) => {
                spinner.finish(format!("Worked for {}", elapsed(started.elapsed())))?;
                return Ok(trail.finish(Outcome::Answered {
                    text: response.output,
                    conversation_id: response.conversation_id,
                }));
            }
            Moment::Stopped => {
                spinner.cancel("Stopped.")?;
                return Ok(trail.finish(Outcome::Stopped));
            }
            Moment::Failed(message) => {
                spinner.fail(message)?;
                return Ok(trail.finish(Outcome::Failed));
            }
        }
    }
}

pub(super) fn elapsed(duration: Duration) -> String {
    match duration.as_secs() {
        0 => "less than a second".into(),
        seconds @ 1..60 => format!("{seconds}s"),
        seconds => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}

fn explain(provider: &str, error: &laravel::Error) -> String {
    let kind = RunFailure::from_provider(provider, error).map_or(FailureKind::Other, |failure| failure.kind);
    let message = kind.message();

    if kind.is_key_fault() {
        format!("{message} Choose another with /key.")
    } else {
        message.to_owned()
    }
}
