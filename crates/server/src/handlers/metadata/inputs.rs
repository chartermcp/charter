//! Wire-level input types for the `/v1/metadata/webhooks` POST/PATCH
//! endpoints, validated inline via [`Valid`](validation::Valid).
//!
//! Resources/fields/permissions DTOs moved to `crates/types`/`crates/registry`
//! so the MCP and config-import surfaces share validation; webhooks have no
//! such surface, so they stay HTTP-only and live here.

use indexmap::IndexMap;
use registry::rules::{NAME_MAX, SHORT_TEXT_MAX};
use serde::Deserialize;
use types::Patch;
use validation::rules::{http_url, max_length, required_str};
use validation::{Validate, ValidationErrors, Validator};

// Local constant, not `registry::rules`: webhooks aren't a registry entity.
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

#[derive(Debug, Deserialize)]
pub(crate) struct UpdateWebhookInput {
    pub url: Option<String>,
    pub event_pattern: Option<String>,
    pub enabled: Option<bool>,
    #[serde(default)]
    pub headers: Patch<IndexMap<String, String>>,
    #[serde(default)]
    pub retry_config: Patch<RetryConfigInput>,
    #[serde(default)]
    pub field_ids: Patch<Vec<String>>,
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
        if let Some(rc) = self.retry_config.as_set() {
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
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::{Request, StatusCode, header};
    use axum::response::Response;
    use serde_json::Value;
    use types::{CreateFieldInput, CreatePermissionInput, CreateResourceInput};
    use validation::{Parsed, Validate};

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

    fn request(content_type: Option<&str>, body: &'static str) -> Request<Body> {
        let mut builder = Request::builder().method("POST").uri("/");
        if let Some(ct) = content_type {
            builder = builder.header(header::CONTENT_TYPE, ct);
        }
        builder.body(Body::from(body)).unwrap()
    }

    async fn body_json(body: Body) -> Value {
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Neither `Parsed<T>` nor its rejection derives `Debug`, so
    /// `Result::unwrap_err` isn't available directly.
    fn expect_rejection<T>(result: Result<T, Response>) -> Response {
        match result {
            Ok(_) => panic!("expected the request to be rejected"),
            Err(response) => response,
        }
    }

    #[tokio::test]
    async fn create_resource_missing_name_is_422_missing_field() {
        let req = request(Some("application/json"), "{}");
        let err = expect_rejection(Parsed::<CreateResourceInput>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "missing_field");
        assert_eq!(body["errors"][0]["source"]["pointer"], "/name");
    }

    #[tokio::test]
    async fn create_resource_empty_body_is_400_invalid_json() {
        let req = request(Some("application/json"), "");
        let err = expect_rejection(Parsed::<CreateResourceInput>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "invalid_json");
    }

    #[tokio::test]
    async fn create_resource_wrong_content_type_is_415() {
        let req = request(Some("text/plain"), r#"{"name":"posts"}"#);
        let err = expect_rejection(Parsed::<CreateResourceInput>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    /// `CreateResourceInput` has no `#[serde(deny_unknown_fields)]`, so
    /// serde's default of silently ignoring unrecognized keys applies.
    #[tokio::test]
    async fn create_resource_extra_keys_are_dropped_not_rejected() {
        let req = request(Some("application/json"), r#"{"name":"posts","bogus":1}"#);
        let Parsed(value) = Parsed::<CreateResourceInput>::from_request(req, &())
            .await
            .unwrap_or_else(|_| panic!("unknown keys should be ignored, not rejected"));
        assert_eq!(value.name, "posts");
    }

    #[tokio::test]
    async fn create_field_missing_required_is_422_missing_field() {
        let req = request(Some("application/json"), "{}");
        let err = expect_rejection(Parsed::<CreateFieldInput>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "missing_field");
        assert_eq!(body["errors"][0]["source"]["pointer"], "/resource_id");
    }

    #[tokio::test]
    async fn create_permission_missing_required_is_422_missing_field() {
        let req = request(Some("application/json"), "{}");
        let err = expect_rejection(Parsed::<CreatePermissionInput>::from_request(req, &()).await);
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(err.into_body()).await;
        assert_eq!(body["errors"][0]["code"], "missing_field");
        assert_eq!(body["errors"][0]["source"]["pointer"], "/resource_id");
    }
}
