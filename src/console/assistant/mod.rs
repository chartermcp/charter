//! `charter assistant`: the console's Assistant as a terminal chat.

mod render;
mod run;

use std::time::Duration;

use laravel::ai::Agent;
use laravel::console::{Choice, Console, PromptError, command};
use laravel::str::Uuid;

use self::run::{Interrupt, Outcome};
use crate::ai::conversations::{self, ConversationDetail, RememberedSelection};
use crate::ai::metrics::Recorder;
use crate::ai::providers::{self, Credential, Selection};
use crate::ai::trail::{RunStatus, Speaker, Step};
use crate::ai::{AssistantAgent, Identity};
use crate::console::error::{self, CliError, Code};
use crate::support::auth_gates;

const HELP: &str = "\
/steps    show the arguments and results of the last run
/history  continue another conversation
/new      start a new conversation
/key      choose another credential
/exit     leave (Ctrl-C at the prompt also works)";

/// Ask Assistant about your resources and records.
///
/// Uses system keys and provider keys from the environment. Press Ctrl-C to stop a run, and pass
/// `-v` to print each step's arguments and results as it finishes.
#[command("assistant")]
pub async fn assistant(
    /// Continue the terminal conversation with this id.
    #[arg(long)]
    conversation: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = chat(console, conversation, json).await.map_err(needs_terminal);

    error::exit(console, json, result)
}

fn needs_terminal(error: laravel::Error) -> laravel::Error {
    match error.downcast_ref::<PromptError>() {
        Some(PromptError::NonInteractive(_)) => interactive_only().into(),
        _ => error,
    }
}

fn interactive_only() -> CliError {
    CliError::new(
        Code::PromptInputEnded,
        "`charter assistant` needs an interactive terminal",
    )
    .next_step("Run it in a terminal without `--no-interaction` or `--json`.")
}

async fn chat(console: &mut Console, conversation: Option<String>, json: bool) -> laravel::Result<()> {
    ensure_available().await?;

    if json {
        return Err(interactive_only().into());
    }

    let mut session = Session::open(console, conversation).await?;

    loop {
        let question = match console.ask("Ask Charter").placeholder("/help").required(true).await {
            Ok(question) => question,
            Err(PromptError::Cancelled) => return Ok(()),
            Err(error) => return Err(error.into()),
        };

        match question.trim() {
            "/exit" => return Ok(()),
            "/help" => console.line(HELP),
            "/steps" => session.show_steps(console),
            "/new" => {
                session.forget();
                console.info("Your next question starts a new conversation.");
            }
            "/history" => session.switch(console).await?,
            "/key" => session.choose_credential(console).await?,
            command if command.starts_with('/') => {
                console.warn("Unknown command. Type /help to see them all.");
            }
            question => Box::pin(session.ask(console, question)).await?,
        }
    }
}

async fn ensure_available() -> laravel::Result<()> {
    if let Some(reason) = providers::assistant_block_reason().await? {
        return Err(CliError::new(Code::AssistantUnavailable, reason)
            .next_step("Check the `CHARTER_*AI*` variables in `.env` and the Assistant settings in the console.")
            .into());
    }

    if providers::has_usable_credential(&Identity::LocalCli).await? {
        return Ok(());
    }

    let next_step = if auth_gates::charter().ai_key_override {
        "Set a provider API key in `.env`."
    } else {
        "Add a system key in the console's Assistant settings, or set a provider API key in `.env`."
    };

    Err(
        CliError::new(Code::AssistantUnavailable, providers::missing_credential())
            .next_step(next_step)
            .into(),
    )
}

struct Session {
    identity: Identity,
    credential: Credential,
    conversation_id: Option<String>,
    steps: Vec<Step>,
    interrupt: Interrupt,
}

impl Session {
    async fn open(console: &mut Console, conversation: Option<String>) -> laravel::Result<Self> {
        let identity = Identity::LocalCli;

        let conversation_id = match conversation {
            Some(id) => Some(id),
            None => pick_start(console, &identity).await?,
        };
        let resumed = match &conversation_id {
            Some(id) => Some(load(&identity, id).await?),
            None => None,
        };
        let remembered = match &conversation_id {
            Some(id) => conversations::remembered(&identity, id).await?.unwrap_or_default(),
            None => RememberedSelection::default(),
        };

        let mut session = Self {
            credential: pick_credential(console, &identity, &remembered).await?,
            identity,
            conversation_id: None,
            steps: Vec::new(),
            interrupt: Interrupt::new(),
        };

        if let Some(conversation) = resumed {
            session.resume(console, conversation);
        }

        Ok(session)
    }

    fn forget(&mut self) {
        self.conversation_id = None;
        self.steps.clear();
    }

    fn resume(&mut self, console: &mut Console, conversation: ConversationDetail) {
        console.info(format!("Continuing conversation {}", conversation.id));

        for message in &conversation.messages {
            match message.role {
                Speaker::User => render::answer(console, &format!("> {}", message.content)),
                Speaker::Assistant => {
                    for step in &message.steps {
                        console.step(render::headline(step));
                    }
                    if let Some(worked) = message.duration_ms.and_then(|elapsed| u64::try_from(elapsed).ok()) {
                        console.step(format!("Worked for {}", run::elapsed(Duration::from_millis(worked))));
                    }
                    match message.status {
                        RunStatus::Stopped => console.warn("You stopped this run."),
                        RunStatus::Failed => console.warn("This run did not finish."),
                        RunStatus::Completed | RunStatus::AwaitingApproval => {}
                    }
                    render::answer(console, &message.content);
                }
            }
        }

        self.conversation_id = Some(conversation.id);
        self.steps = conversation
            .messages
            .into_iter()
            .next_back()
            .map(|message| message.steps)
            .unwrap_or_default();
    }

    async fn switch(&mut self, console: &mut Console) -> laravel::Result<()> {
        if conversations::list(&self.identity).await?.is_empty() {
            console.info("No saved conversations yet.");
            return Ok(());
        }

        let Some(id) = unless_cancelled(pick_conversation(console).await)? else {
            return Ok(());
        };
        let conversation = load(&self.identity, &id).await?;
        self.resume(console, conversation);

        Ok(())
    }

    async fn choose_credential(&mut self, console: &mut Console) -> laravel::Result<()> {
        let current = RememberedSelection {
            key_id: self.credential.key_id,
            provider: Some(self.credential.provider.clone()),
        };

        if let Some(credential) = unless_cancelled(pick_credential(console, &self.identity, &current).await)? {
            self.credential = credential;
        }

        Ok(())
    }

    fn show_steps(&self, console: &mut Console) {
        if self.steps.is_empty() {
            console.info("The last run has no steps to show.");
        }

        for step in &self.steps {
            console.step(render::headline(step));
            render::details(console, step);
        }
    }

    async fn ask(&mut self, console: &mut Console, question: &str) -> laravel::Result<()> {
        // Resolve on every question, so turning Assistant or a key off applies to an open session.
        let resolved = match providers::resolve(&self.identity, self.credential.selection()).await {
            Ok(resolved) => resolved,
            Err(error) => {
                console.error(error.message);
                return Ok(());
            }
        };

        if let Some(id) = &self.conversation_id {
            conversations::close_stopped_run(&self.identity, id).await?;
        }

        let run_id = laravel::str::uuid7();
        let meta = resolved.run_metadata(run_id);

        let pending = AssistantAgent::new(&self.identity, resolved.target())
            .await?
            .for_user(&self.identity)
            .conversation(self.conversation_id.clone())
            .meta(meta)
            .prompt(question);
        let (recorder, stream) = Recorder::start(
            run_id,
            &self.identity,
            self.conversation_id.as_deref(),
            &resolved.provider,
            question,
            pending,
        )
        .await;

        let finished = run::follow(console, stream, &resolved.provider, &recorder, &mut self.interrupt).await?;
        self.steps = finished.steps;

        let stopped = matches!(finished.outcome, Outcome::Stopped);

        match &finished.outcome {
            Outcome::Answered { conversation_id, .. } => self.conversation_id.clone_from(conversation_id),
            // An unfinished run never reports the conversation it created, so look it up to keep
            // follow-ups in the same one.
            Outcome::Stopped | Outcome::Failed if self.conversation_id.is_none() => {
                self.conversation_id = conversations::created_by_run(&self.identity, run_id).await?;
            }
            Outcome::Stopped | Outcome::Failed => {}
        }

        if let Some(id) = &self.conversation_id {
            recorder.in_conversation(id);
        }
        recorder.finish().await;

        match finished.outcome {
            Outcome::Answered { text, .. } => {
                if text.trim().is_empty() {
                    console.warn("Assistant stopped without an answer. Ask again, or narrow the question.");
                } else {
                    render::answer(console, &text);
                }
            }
            Outcome::Stopped | Outcome::Failed => {
                if stopped && let Some(id) = &self.conversation_id {
                    conversations::stop_run(&self.identity, id, run_id).await?;
                }
            }
        }

        Ok(())
    }
}

/// Treat Ctrl-C at a menu inside the chat as going back to the question prompt.
fn unless_cancelled<T>(result: laravel::Result<T>) -> laravel::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if matches!(error.downcast_ref(), Some(PromptError::Cancelled)) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn load(identity: &Identity, id: &str) -> laravel::Result<ConversationDetail> {
    conversations::find(identity, id).await?.ok_or_else(|| {
        CliError::new(
            Code::LookupNotFound,
            format!("no terminal conversation has the id `{id}`"),
        )
        .next_step("Run `charter assistant` and choose one from the list.")
        .into()
    })
}

async fn pick_start(console: &mut Console, identity: &Identity) -> laravel::Result<Option<String>> {
    if conversations::list(identity).await?.is_empty() {
        return Ok(None);
    }

    let resume = console
        .choice(
            "How would you like to start?",
            [
                Choice::new(false, "Start a new conversation"),
                Choice::new(true, "Continue a saved conversation"),
            ],
        )
        .await?;

    if resume {
        pick_conversation(console).await.map(Some)
    } else {
        Ok(None)
    }
}

async fn pick_conversation(console: &mut Console) -> laravel::Result<String> {
    let id = console
        .search("Which conversation?", |query: String| async move {
            let query = query.to_lowercase();

            Ok(conversations::list(&Identity::LocalCli)
                .await?
                .into_iter()
                .filter(move |conversation| conversation.title.to_lowercase().contains(&query))
                .map(|conversation| {
                    let updated_on = conversation.updated_at.chars().take(10).collect::<String>();
                    Choice::new(conversation.id, conversation.title).hint(updated_on)
                }))
        })
        .placeholder("Search by title")
        .await?;

    Ok(id)
}

/// Choose between the system keys and environment credentials, starting from the remembered one or
/// the one Assistant would pick by itself.
async fn pick_credential(
    console: &mut Console,
    identity: &Identity,
    remembered: &RememberedSelection,
) -> laravel::Result<Credential> {
    let credentials = providers::credentials(identity).await?;
    let default = providers::resolve(
        identity,
        Selection {
            remembered_key_id: remembered.key_id,
            remembered_provider: remembered.provider.as_deref(),
            ..Selection::default()
        },
    )
    .await
    .ok()
    .and_then(|resolved| find_credential(&credentials, resolved.key_id, &resolved.provider));

    let choices = credentials
        .iter()
        .map(|credential| Choice::new(credential.clone(), credential.label()));
    let mut prompt = console.choice("Which credential should Assistant use?", choices);

    if let Some(default) = default {
        prompt = prompt.default(default);
    }

    Ok(prompt.await?)
}

fn find_credential(credentials: &[Credential], key_id: Option<Uuid>, provider: &str) -> Option<Credential> {
    credentials
        .iter()
        .find(|credential| credential.key_id == key_id && credential.provider == provider)
        .cloned()
}
