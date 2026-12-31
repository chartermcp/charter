use laravel::ai::{self, Agent, Stream};
use laravel::auth::Authenticated;
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;
use laravel::stream::StreamExt;
use serde_json::json;

use super::hide_when_env_disabled;
use crate::ai::failure::{FailureKind, RunFailure};
use crate::ai::metrics::Recorder;
use crate::ai::providers::{self, Selection};
use crate::ai::{AssistantAgent, Identity, conversations};
use crate::models::User;

#[laravel::input]
#[validate(authenticated)]
pub struct MessageInput {
    #[validate(required, max_length(20000))]
    pub message: String,
    pub conversation_id: Option<String>,
    pub key_id: Option<String>,
    pub provider: Option<String>,
}

/// Response headers that name the run while it streams, so the browser can stop or reopen it.
const CONVERSATION_HEADER: &str = "x-assistant-conversation";
const RUN_HEADER: &str = "x-assistant-run";

fn error_response(status: u16, message: impl Into<String>) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
        Json(json!({ "message": message.into() })),
    )
        .into_response()
}

/// Stream a run in the SDK's own event format. The SDK's response sends one fixed message for every
/// failure and logs the provider's text, so this one names the cause and reports a [`RunFailure`].
pub fn event_stream(provider: String, mut run: Stream<String>, recorder: Recorder) -> EventStream {
    EventStream::channel(async move |sse| {
        while let Some(event) = run.next().await {
            recorder.observe(&event);

            match event {
                Ok(event) => {
                    let finished = matches!(event, ai::Event::Finished(_));
                    let message = Event::new(event.event_name(), serde_json::to_string(&event)?);

                    if finished {
                        recorder.finish().await;
                        return sse.send(message).await;
                    }
                    sse.send(message).await?;
                }
                Err(error) => {
                    recorder.finish().await;
                    let failure = RunFailure::from_provider(&provider, &error);
                    let kind = failure.as_ref().map_or(FailureKind::Other, |failure| failure.kind);
                    let payload = json!({ "type": "error", "message": failure_message(kind) });
                    // Report the failure even when the client has already left.
                    let _ = sse.send(Event::new("error", payload.to_string())).await;

                    return Err(failure.map_or(error, Into::into));
                }
            }
        }

        recorder.ended_early();
        recorder.finish().await;

        Ok(())
    })
    .without_end_event()
}

fn failure_message(kind: FailureKind) -> String {
    let message = kind.message();

    if kind.is_key_fault() {
        format!("{message} Choose another key, or check this one in Settings.")
    } else {
        message.to_owned()
    }
}

fn optional(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<MessageInput>,
) -> laravel::Result<Response> {
    hide_when_env_disabled()?;

    let identity = Identity::from(&user);
    let conversation_id = optional(input.conversation_id.as_deref()).map(str::to_owned);
    let mut remembered = conversations::RememberedSelection::default();

    if let Some(id) = &conversation_id {
        match conversations::remembered(&identity, id).await? {
            Some(selection) => remembered = selection,
            None => return Ok(error_response(404, "Conversation not found.")),
        }
    }

    let key_id = match optional(input.key_id.as_deref()) {
        Some(raw) => match raw.parse() {
            Ok(id) => Some(id),
            Err(_) => return Ok(error_response(422, "The selected key was not found.")),
        },
        None => None,
    };

    let requested_provider = optional(input.provider.as_deref());

    let resolved = match providers::resolve(
        &identity,
        Selection {
            key_id,
            // A stored key is always named by its id, so a provider alone means the deployment's credential.
            environment_only: key_id.is_none() && requested_provider.is_some(),
            provider: requested_provider,
            provider_required: requested_provider.is_some(),
            remembered_key_id: remembered.key_id,
            remembered_provider: remembered.provider.as_deref(),
        },
    )
    .await
    {
        Ok(resolved) => resolved,
        Err(error) => return Ok(error_response(error.status, error.message)),
    };

    let agent = AssistantAgent::new(&identity, resolved.target()).await?;
    let prompt = input.message.trim();
    let run_id = laravel::str::uuid7();
    let meta = resolved.run_metadata(run_id);

    let conversation_id = match conversation_id {
        Some(id) => {
            conversations::close_stopped_run(&identity, &id).await?;
            id
        }
        None => conversations::start(&identity, prompt, &meta).await?,
    };

    let pending = agent
        .for_user(&identity)
        .resume(conversation_id.as_str())
        .meta(meta)
        .prompt(prompt);
    let (recorder, stream) = Recorder::start(
        run_id,
        &identity,
        Some(&conversation_id),
        &resolved.provider,
        prompt,
        pending,
    )
    .await;

    let headers = [(CONVERSATION_HEADER, conversation_id), (RUN_HEADER, run_id.to_string())];

    Ok((headers, event_stream(resolved.provider, stream, recorder)).into_response())
}
