//! The same checks `/registry/webhooks` applies before a row is stored.

use kernel::registry::rules::{NAME_MAX, SHORT_TEXT_MAX};
use kernel::types::limits::RetryPolicy;
use kernel::validation::rules::{http_url, max_length, required_str};
use kernel::validation::{FieldError, ValidationErrors, Validator};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Draft;

/// Matches the HTTP create body. Not a registry identifier: webhook names may
/// contain hyphens (`posts-to-slack`).
const URL_MAX: usize = 2048;

const INTERNAL_URL: &str = "webhook url must not target an internal or loopback address";

/// Refuse a create that the HTTP API would refuse.
pub(super) fn create(draft: &Draft) -> Result<(), ValidationErrors> {
    let mut v = Validator::new();
    v.check("name", &draft.name.as_str(), |s| required_str(s))
        .check("name", &draft.name.as_str(), |s| max_length(s, NAME_MAX));
    check_url(&mut v, &draft.url);
    check_event_pattern(&mut v, &draft.event_pattern);
    if let Some(headers) = &draft.headers {
        check_headers(&mut v, headers);
    }
    if let Some(retry) = &draft.retry {
        check_retry(&mut v, retry);
    }
    v.finish()
}

/// Refuse an update that the HTTP API would refuse. Only the fields being
/// written are checked.
pub(super) fn update(
    url: Option<&str>,
    event_pattern: Option<&str>,
    headers: Option<&Value>,
    retry: Option<&Value>,
) -> Result<(), ValidationErrors> {
    let mut v = Validator::new();
    if let Some(url) = url {
        check_url(&mut v, url);
    }
    if let Some(event_pattern) = event_pattern {
        check_event_pattern(&mut v, event_pattern);
    }
    if let Some(headers) = headers {
        check_headers(&mut v, headers);
    }
    if let Some(retry) = retry {
        check_retry(&mut v, retry);
    }
    v.finish()
}

/// The retry policy in the camelCase shape the `retry_config` column stores.
pub(super) fn retry_column(value: &Value) -> Result<Value, ValidationErrors> {
    let parsed = parse_retry(value)?;
    Ok(json!({
        "maxAttempts": parsed.max_attempts,
        "backoffMultiplier": parsed.backoff_multiplier,
        "initialDelayMs": parsed.initial_delay_ms,
        "maxDelayMs": parsed.max_delay_ms,
    }))
}

/// First problem with a URL, for a prompt that can only show one line.
pub(super) fn url_message(value: &str) -> Result<(), String> {
    if let Err((_, why)) = required_str(value) {
        return Err(why);
    }
    if let Err((_, why)) = max_length(value, URL_MAX) {
        return Err(why);
    }
    if let Err((_, why)) = http_url(value) {
        return Err(why);
    }
    if server::jobs::ssrf::is_obviously_internal_host(value) {
        return Err(INTERNAL_URL.to_owned());
    }
    Ok(())
}

/// First problem with a name, for a prompt that can only show one line.
pub(super) fn name_message(value: &str) -> Result<(), String> {
    if let Err((_, why)) = required_str(value) {
        return Err(why);
    }
    if let Err((_, why)) = max_length(value, NAME_MAX) {
        return Err(why);
    }
    Ok(())
}

/// First problem with an event pattern, for a prompt that can only show one line.
pub(super) fn event_pattern_message(value: &str) -> Result<(), String> {
    if let Err((_, why)) = required_str(value) {
        return Err(why);
    }
    if let Err((_, why)) = max_length(value, SHORT_TEXT_MAX) {
        return Err(why);
    }
    Ok(())
}

fn check_url(v: &mut Validator, url: &str) {
    v.check("url", &url, |s| required_str(s))
        .check("url", &url, |s| max_length(s, URL_MAX))
        .check("url", &url, |s| http_url(s));
    if server::jobs::ssrf::is_obviously_internal_host(url) {
        v.push("url", "invalid_url", INTERNAL_URL);
    }
}

fn check_event_pattern(v: &mut Validator, pattern: &str) {
    v.check("event_pattern", &pattern, |s| required_str(s))
        .check("event_pattern", &pattern, |s| max_length(s, SHORT_TEXT_MAX));
}

fn check_headers(v: &mut Validator, value: &Value) {
    let Some(object) = value.as_object() else {
        v.push(
            "headers",
            "invalid",
            "must be a JSON object of string values",
        );
        return;
    };
    for (key, item) in object {
        if !item.is_string() {
            v.push("headers", "invalid", format!("`{key}` must be a string"));
        }
    }
}

fn check_retry(v: &mut Validator, value: &Value) {
    let parsed = match parse_retry(value) {
        Ok(parsed) => parsed,
        Err(errors) => {
            for error in errors.errors {
                v.push(error.field, error.code, error.message);
            }
            return;
        }
    };
    let policy = RetryPolicy {
        max_attempts: parsed.max_attempts,
        backoff_multiplier: parsed.backoff_multiplier,
        initial_delay_ms: parsed.initial_delay_ms,
        max_delay_ms: parsed.max_delay_ms,
    };
    for violation in policy.violations() {
        v.push(violation.field, "out_of_range", violation.message);
    }
}

fn parse_retry(value: &Value) -> Result<RetryInput, ValidationErrors> {
    serde_json::from_value(value.clone()).map_err(|err| ValidationErrors {
        errors: vec![FieldError {
            field: "retry_config".to_owned(),
            code: "invalid",
            message: err.to_string(),
        }],
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetryInput {
    #[serde(rename = "maxAttempts", alias = "max_attempts")]
    max_attempts: u32,
    #[serde(rename = "backoffMultiplier", alias = "backoff_multiplier")]
    backoff_multiplier: f64,
    #[serde(rename = "initialDelayMs", alias = "initial_delay_ms")]
    initial_delay_ms: u64,
    #[serde(rename = "maxDelayMs", alias = "max_delay_ms")]
    max_delay_ms: u64,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::commands::webhooks::Draft;

    fn draft() -> Draft {
        Draft {
            name: "posts-hook".to_owned(),
            url: "https://hooks.example.com/posts".to_owned(),
            event_pattern: "posts.*".to_owned(),
            enabled: None,
            headers: None,
            retry: None,
            field_ids: Vec::new(),
        }
    }

    #[test]
    fn a_hyphenated_name_and_https_url_are_accepted() {
        assert!(create(&draft()).is_ok());
    }

    #[test]
    fn a_loopback_url_is_refused() {
        let mut draft = draft();
        draft.url = "http://127.0.0.1/hook".to_owned();

        let err = create(&draft).expect_err("loopback");

        assert!(
            err.errors
                .iter()
                .any(|error| error.field == "url" && error.code == "invalid_url"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn a_non_http_url_is_refused() {
        let mut draft = draft();
        draft.url = "ftp://hooks.example.com/posts".to_owned();

        let err = create(&draft).expect_err("ftp");

        assert!(
            err.errors
                .iter()
                .any(|error| error.field == "url" && error.code == "invalid_url")
        );
    }

    #[test]
    fn retry_above_the_delivery_cap_is_refused() {
        let mut draft = draft();
        draft.retry = Some(json!({
            "maxAttempts": kernel::types::limits::MAX_WEBHOOK_ATTEMPTS + 1,
            "backoffMultiplier": 2.0,
            "initialDelayMs": 1000,
            "maxDelayMs": 60_000,
        }));

        let err = create(&draft).expect_err("over the cap");

        assert!(
            err.errors
                .iter()
                .any(|error| error.field == "retry_config.max_attempts"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn snake_case_retry_keys_are_stored_as_camel_case() {
        let stored = retry_column(&json!({
            "max_attempts": 3,
            "backoff_multiplier": 2.0,
            "initial_delay_ms": 1000,
            "max_delay_ms": 60_000,
        }))
        .expect("retry");

        assert_eq!(stored["maxAttempts"], json!(3));
        assert_eq!(stored["backoffMultiplier"], json!(2.0));
    }
}
