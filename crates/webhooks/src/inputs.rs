//! Wire-level (HTTP) input types for the webhook create/patch endpoints.
//!
//! These own the JSON shape and validation rules; the [`Valid`](validation::Valid)
//! extractor parses + validates them before a handler runs, and the handler
//! lowers them into the [`types`](crate::types) repository inputs.
//!
//! - `Create` booleans are `Option<bool>` so a missing key falls back to the
//!   column default at write time.
//! - `Patch` fields are `Option<T>`; only present keys are applied. The
//!   nullable JSON columns use `Option<Option<T>>` to tell "set null" apart
//!   from "leave untouched".
//! - Unknown JSON keys are dropped by `Valid` before we see the struct.

use indexmap::IndexMap;
use serde::Deserialize;
use validation::rules::{http_url, max_length, required_str};
use validation::{Validate, ValidationErrors, Validator};

const NAME_MAX: usize = 63; // matches Postgres identifier limit
const SHORT_TEXT_MAX: usize = 255;
const URL_MAX: usize = 2048;

#[derive(Debug, Deserialize)]
pub(crate) struct CreateWebhookInput {
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: Option<bool>,
    pub headers: Option<IndexMap<String, String>>,
    pub retry_config: Option<RetryConfigInput>,
    pub field_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RetryConfigInput {
    pub max_attempts: u32,
    pub backoff_multiplier: f64,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
}

impl Validate for CreateWebhookInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name.as_str(), |s| required_str(s))
            .check("name", &self.name.as_str(), |s| max_length(s, NAME_MAX))
            .check("url", &self.url.as_str(), |s| required_str(s))
            .check("url", &self.url.as_str(), |s| max_length(s, URL_MAX))
            .check("url", &self.url.as_str(), |s| http_url(s))
            .check("event_pattern", &self.event_pattern.as_str(), |s| {
                required_str(s)
            })
            .check("event_pattern", &self.event_pattern.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        if let Some(rc) = &self.retry_config {
            validate_retry_config(&mut v, rc);
        }
        v.finish()
    }
}

#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Deserialize)]
pub(crate) struct UpdateWebhookInput {
    pub url: Option<String>,
    pub event_pattern: Option<String>,
    pub enabled: Option<bool>,
    pub headers: Option<Option<IndexMap<String, String>>>,
    pub retry_config: Option<Option<RetryConfigInput>>,
    pub field_ids: Option<Option<Vec<String>>>,
}

impl Validate for UpdateWebhookInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        if let Some(u) = &self.url {
            v.check("url", &u.as_str(), |s| required_str(s))
                .check("url", &u.as_str(), |s| max_length(s, URL_MAX))
                .check("url", &u.as_str(), |s| http_url(s));
        }
        if let Some(p) = &self.event_pattern {
            v.check("event_pattern", &p.as_str(), |s| required_str(s))
                .check("event_pattern", &p.as_str(), |s| {
                    max_length(s, SHORT_TEXT_MAX)
                });
        }
        if let Some(Some(rc)) = &self.retry_config {
            validate_retry_config(&mut v, rc);
        }
        v.finish()
    }
}

fn validate_retry_config(v: &mut Validator, rc: &RetryConfigInput) {
    if rc.max_attempts == 0 {
        v.push(
            "retry_config.max_attempts",
            "out_of_range",
            "must be at least 1",
        );
    }
    if rc.max_attempts > 50 {
        v.push(
            "retry_config.max_attempts",
            "out_of_range",
            "must be at most 50",
        );
    }
    if !(rc.backoff_multiplier >= 1.0 && rc.backoff_multiplier <= 10.0) {
        v.push(
            "retry_config.backoff_multiplier",
            "out_of_range",
            "must be between 1.0 and 10.0",
        );
    }
    if rc.initial_delay_ms == 0 {
        v.push(
            "retry_config.initial_delay_ms",
            "out_of_range",
            "must be at least 1",
        );
    }
    if rc.max_delay_ms < rc.initial_delay_ms {
        v.push(
            "retry_config.max_delay_ms",
            "out_of_range",
            "must be greater than or equal to initial_delay_ms",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{CreateWebhookInput, RetryConfigInput};
    use validation::Validate;

    fn valid_retry() -> RetryConfigInput {
        RetryConfigInput {
            max_attempts: 3,
            backoff_multiplier: 2.0,
            initial_delay_ms: 1000,
            max_delay_ms: 60_000,
        }
    }

    fn base(name: &str) -> CreateWebhookInput {
        CreateWebhookInput {
            name: name.to_owned(),
            url: "https://hooks.example.com/x".to_owned(),
            event_pattern: "posts.*".to_owned(),
            enabled: None,
            headers: None,
            retry_config: None,
            field_ids: None,
        }
    }

    #[test]
    fn accepts_a_well_formed_create() {
        assert!(base("notifier").validate().is_ok());
    }

    #[test]
    fn rejects_non_http_url() {
        let mut input = base("notifier");
        input.url = "ftp://nope.example.com".to_owned();
        let err = input.validate().expect_err("should reject ftp url");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "url" && e.code == "invalid_url"),
            "expected invalid_url on url: {:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_zero_max_attempts() {
        let mut input = base("notifier");
        input.retry_config = Some(RetryConfigInput {
            max_attempts: 0,
            ..valid_retry()
        });
        let err = input.validate().expect_err("zero attempts is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "retry_config.max_attempts" && e.code == "out_of_range"),
            "expected out_of_range on max_attempts: {:?}",
            err.errors
        );
    }

    #[test]
    fn rejects_max_delay_below_initial() {
        let mut input = base("notifier");
        input.retry_config = Some(RetryConfigInput {
            initial_delay_ms: 5000,
            max_delay_ms: 1000,
            ..valid_retry()
        });
        let err = input.validate().expect_err("max < initial is invalid");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "retry_config.max_delay_ms" && e.code == "out_of_range")
        );
    }
}
