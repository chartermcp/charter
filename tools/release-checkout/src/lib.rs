//! Resolve the GitHub release tag a CircleCI release job should check out.

use serde_json::Value;
use thiserror::Error;

/// Environment values used to pick a release tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inputs {
    /// Pipeline parameter `release_tag`.
    pub release_tag: String,
    /// Git tag from `CIRCLE_TAG`.
    pub circle_tag: String,
    /// CircleCI pipeline event name.
    pub event_name: String,
}

/// Successful tag resolution: either a tag to check out, or a skip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Check out this tag.
    Tag(String),
    /// Halt the job without failing it.
    Skip(String),
}

/// Failure while resolving a release tag.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// No tag source was available for this pipeline.
    #[error("no release tag: publish a GitHub Release, push a vX.Y.Z tag, or set pipeline parameter release_tag")]
    MissingTag,
    /// Custom webhook pipeline is missing its payload.
    #[error("CircleCI pipeline is missing the custom webhook payload")]
    MissingWebhookPayload,
    /// `CIRCLE_TOKEN` was empty.
    #[error("CIRCLE_TOKEN is required to read the GitHub release webhook payload")]
    MissingCircleToken,
    /// `CIRCLE_PIPELINE_ID` was empty.
    #[error("CIRCLE_PIPELINE_ID is required to read the GitHub release webhook payload")]
    MissingPipelineId,
    /// CircleCI pipeline API request failed.
    #[error("could not read CircleCI pipeline {pipeline_id}: {source}")]
    PipelineRequest {
        /// Pipeline id that was requested.
        pipeline_id: String,
        /// Underlying HTTP error.
        #[source]
        source: ureq::Error,
    },
    /// CircleCI pipeline API returned non-JSON.
    #[error("CircleCI pipeline {pipeline_id} response is not JSON: {source}")]
    PipelineJson {
        /// Pipeline id that was requested.
        pipeline_id: String,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },
    /// Webhook body was not valid JSON.
    #[error("custom webhook payload is not JSON: {0}")]
    InvalidWebhookJson(#[source] serde_json::Error),
    /// Webhook body was JSON but not an object.
    #[error("custom webhook payload is not a JSON object")]
    WebhookNotObject,
    /// Published release omitted `tag_name`.
    #[error("published GitHub release is missing tag_name")]
    MissingTagName,
}

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<Inputs>();
    assert_send_sync::<Outcome>();
    assert_send_sync::<Error>();
};

/// Pick a release tag from `RELEASE_TAG`, then `CIRCLE_TAG`, then a webhook payload.
///
/// # Errors
///
/// Returns an error if:
/// - `release_tag` and `circle_tag` are empty and the event is not `custom_webhook`
///   ([`Error::MissingTag`])
/// - the webhook payload is not a JSON object ([`Error::WebhookNotObject`])
/// - a published release has no `tag_name` ([`Error::MissingTagName`])
///
/// # Examples
///
/// ```
/// use release_checkout::{resolve, Inputs, Outcome};
///
/// let inputs = Inputs {
///     release_tag: "v1.0.0".to_owned(),
///     ..Inputs::default()
/// };
/// assert_eq!(resolve(&inputs, None)?, Outcome::Tag("v1.0.0".to_owned()));
/// # Ok::<(), release_checkout::Error>(())
/// ```
pub fn resolve(inputs: &Inputs, webhook_payload: Option<&Value>) -> Result<Outcome, Error> {
    if let Some(tag) = nonempty(&inputs.release_tag) {
        return Ok(Outcome::Tag(tag.to_owned()));
    }
    if let Some(tag) = nonempty(&inputs.circle_tag) {
        return Ok(Outcome::Tag(tag.to_owned()));
    }
    if inputs.event_name.trim() != "custom_webhook" {
        return Err(Error::MissingTag);
    }

    match webhook_payload {
        None => Ok(Outcome::Skip(
            "Skipping custom webhook with an empty payload.".to_owned(),
        )),
        Some(payload) => resolve_webhook(payload),
    }
}

/// Fetch the custom webhook payload for the current CircleCI pipeline.
///
/// # Errors
///
/// Returns an error if:
/// - `token` is empty ([`Error::MissingCircleToken`])
/// - `pipeline_id` is empty ([`Error::MissingPipelineId`])
/// - the CircleCI request fails ([`Error::PipelineRequest`])
/// - the response is not JSON ([`Error::PipelineJson`])
/// - the pipeline is missing the webhook body ([`Error::MissingWebhookPayload`])
/// - the webhook body is not JSON ([`Error::InvalidWebhookJson`])
///
/// # Examples
///
/// ```no_run
/// use release_checkout::fetch_webhook_payload;
///
/// let payload = fetch_webhook_payload("token", "pipeline-id")?;
/// # let _ = payload;
/// # Ok::<(), release_checkout::Error>(())
/// ```
pub fn fetch_webhook_payload(token: &str, pipeline_id: &str) -> Result<Option<Value>, Error> {
    if token.trim().is_empty() {
        return Err(Error::MissingCircleToken);
    }
    if pipeline_id.trim().is_empty() {
        return Err(Error::MissingPipelineId);
    }

    let url = format!("https://circleci.com/api/v2/pipeline/{pipeline_id}");
    let mut response = ureq::get(&url)
        .header("Circle-Token", token)
        .header("Accept", "application/json")
        .call()
        .map_err(|source| Error::PipelineRequest {
            pipeline_id: pipeline_id.to_owned(),
            source,
        })?;
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|source| Error::PipelineRequest {
            pipeline_id: pipeline_id.to_owned(),
            source,
        })?;
    let pipeline: Value = serde_json::from_str(&body).map_err(|source| Error::PipelineJson {
        pipeline_id: pipeline_id.to_owned(),
        source,
    })?;
    webhook_body_from_pipeline(&pipeline)
}

fn parse_webhook_body(body: &Value) -> Result<Option<Value>, Error> {
    match body {
        Value::Null => Ok(None),
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text == "{}" {
                return Ok(None);
            }
            serde_json::from_str(text).map(Some).map_err(Error::InvalidWebhookJson)
        }
        Value::Object(map) if map.is_empty() => Ok(None),
        other => Ok(Some(other.clone())),
    }
}

fn webhook_body_from_pipeline(pipeline: &Value) -> Result<Option<Value>, Error> {
    let params = pipeline.get("trigger_parameters").unwrap_or(&Value::Null);
    let body = params
        .get("webhook")
        .and_then(|webhook| webhook.get("body"))
        .or_else(|| params.get("webhook.body"))
        .ok_or(Error::MissingWebhookPayload)?;
    parse_webhook_body(body)
}

fn resolve_webhook(payload: &Value) -> Result<Outcome, Error> {
    let Some(object) = payload.as_object() else {
        return Err(Error::WebhookNotObject);
    };

    if object.contains_key("zen") && !object.contains_key("release") {
        return Ok(Outcome::Skip("Skipping GitHub ping.".to_owned()));
    }

    let action = object.get("action").and_then(Value::as_str);
    let release = object.get("release").and_then(Value::as_object);
    let draft = release
        .and_then(|release| release.get("draft"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if action != Some("published") || draft {
        return Ok(Outcome::Skip(format!(
            "Skipping GitHub release action {action:?} (draft={draft})."
        )));
    }

    let tag = release
        .and_then(|release| release.get("tag_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or(Error::MissingTagName)?;
    Ok(Outcome::Tag(tag.to_owned()))
}

fn nonempty(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.is_empty() { None } else { Some(value) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::assert_matches;

    fn webhook_inputs() -> Inputs {
        Inputs {
            event_name: "custom_webhook".to_owned(),
            ..Inputs::default()
        }
    }

    fn published_payload() -> Value {
        json!({
            "action": "published",
            "release": { "tag_name": "v1.0.0-rc.1", "draft": false }
        })
    }

    #[test]
    fn release_tag_wins_over_circle_tag_and_webhook() {
        let inputs = Inputs {
            release_tag: "v1.2.3".to_owned(),
            circle_tag: "v9.9.9".to_owned(),
            event_name: "custom_webhook".to_owned(),
        };
        let outcome = resolve(&inputs, Some(&published_payload())).unwrap();
        assert_eq!(outcome, Outcome::Tag("v1.2.3".to_owned()));
    }

    #[test]
    fn release_tag_retries_an_existing_release_without_a_webhook() {
        let inputs = Inputs {
            release_tag: "v1.0.0-rc.1".to_owned(),
            event_name: "api".to_owned(),
            ..Inputs::default()
        };
        let outcome = resolve(&inputs, None).unwrap();
        assert_eq!(outcome, Outcome::Tag("v1.0.0-rc.1".to_owned()));
    }

    #[test]
    fn api_retry_without_release_tag_fails() {
        let inputs = Inputs {
            event_name: "api".to_owned(),
            ..Inputs::default()
        };
        let error = resolve(&inputs, None).unwrap_err();
        assert_matches!(error, Error::MissingTag);
    }

    #[test]
    fn circle_tag_wins_over_webhook() {
        let inputs = Inputs {
            circle_tag: "v1.0.0".to_owned(),
            event_name: "custom_webhook".to_owned(),
            ..Inputs::default()
        };
        let outcome = resolve(&inputs, Some(&published_payload())).unwrap();
        assert_eq!(outcome, Outcome::Tag("v1.0.0".to_owned()));
    }

    #[test]
    fn published_payload_returns_tag_name() {
        let outcome = resolve(&webhook_inputs(), Some(&published_payload())).unwrap();
        assert_eq!(outcome, Outcome::Tag("v1.0.0-rc.1".to_owned()));
    }

    #[test]
    fn ping_created_prereleased_draft_and_empty_payloads_skip() {
        let cases = [
            json!({ "zen": "Keep it logically awesome.", "hook_id": 1 }),
            json!({ "action": "created", "release": { "tag_name": "v1.0.0-rc.1", "draft": false } }),
            json!({ "action": "prereleased", "release": { "tag_name": "v1.0.0-rc.1", "draft": false } }),
            json!({ "action": "published", "release": { "tag_name": "v1.0.0-rc.1", "draft": true } }),
        ];
        for payload in cases {
            match resolve(&webhook_inputs(), Some(&payload)).unwrap() {
                Outcome::Skip(_) => {}
                other => panic!("expected skip for {payload}, got {other:?}"),
            }
        }

        match resolve(&webhook_inputs(), None).unwrap() {
            Outcome::Skip(_) => {}
            other => panic!("expected skip for empty payload, got {other:?}"),
        }
    }

    #[test]
    fn published_payload_without_tag_name_fails() {
        let payload = json!({ "action": "published", "release": { "draft": false } });
        let error = resolve(&webhook_inputs(), Some(&payload)).unwrap_err();
        assert_matches!(error, Error::MissingTagName);
    }

    #[test]
    fn empty_webhook_body_is_treated_as_missing() {
        assert_eq!(parse_webhook_body(&json!("{}")).unwrap(), None);
        assert_eq!(parse_webhook_body(&json!("")).unwrap(), None);
        assert_eq!(parse_webhook_body(&json!({})).unwrap(), None);
    }

    #[test]
    fn pipeline_payload_reads_nested_or_flat_webhook_body() {
        let nested = json!({
            "trigger_parameters": {
                "webhook": { "body": published_payload().to_string() }
            }
        });
        let flat = json!({
            "trigger_parameters": {
                "webhook.body": published_payload()
            }
        });
        assert_eq!(webhook_body_from_pipeline(&nested).unwrap(), Some(published_payload()));
        assert_eq!(webhook_body_from_pipeline(&flat).unwrap(), Some(published_payload()));
    }
}
