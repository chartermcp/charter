//! Wire-level input types for the registry POST/PATCH endpoints.
//!
//! Notes on the shape:
//!   - All Create types use `Option<bool>` for booleans so missing keys fall
//!     back to the column default at write time. The services turn this into
//!     an explicit `COALESCE` to the SQL default.
//!   - Patch types use `Option<T>` for every field; only the keys present in
//!     the request body are applied.
//!   - Unknown JSON keys are dropped by the [`Valid`](validation::Valid)
//!     extractor before we ever see the struct.

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;
use validation::rules::{http_url, identifier, max_length, one_of, required_str};
use validation::{Validate, ValidationErrors, Validator};

const NAME_MAX: usize = 63; // matches Postgres identifier limit
const SHORT_TEXT_MAX: usize = 255;
const LONG_TEXT_MAX: usize = 4096;
const URL_MAX: usize = 2048;

const ACTIONS: &[&str] = &["create", "read", "update", "delete"];

const FIELD_TYPES: &[&str] = &[
    "string",
    "number",
    "boolean",
    "datetime",
    "timestamp",
    "json",
    "uuid",
    "text",
    "enum",
    "relation",
];

// -- Resources -----------------------------------------------------------

#[derive(Debug, Deserialize)]
pub(crate) struct CreateResource {
    pub name: String,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

impl Validate for CreateResource {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name.as_str(), |s| required_str(s))
            .check("name", &self.name.as_str(), |s| max_length(s, NAME_MAX))
            .check("name", &self.name.as_str(), |s| identifier(s));
        if let Some(d) = &self.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        v.finish()
    }
}

#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Deserialize)]
pub(crate) struct UpdateResource {
    pub description: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

impl Validate for UpdateResource {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        if let Some(Some(d)) = &self.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        v.finish()
    }
}

// -- Permissions ---------------------------------------------------------

#[derive(Debug, Deserialize)]
pub(crate) struct CreatePermission {
    pub resource_id: Uuid,
    pub role: String,
    pub action: String,
    #[serde(default)]
    pub fields: Vec<String>,
    pub filters: Option<Vec<Value>>,
    pub checks: Option<Vec<Value>>,
}

impl Validate for CreatePermission {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("role", &self.role.as_str(), |s| required_str(s))
            .check("role", &self.role.as_str(), |s| max_length(s, NAME_MAX))
            .check("action", &self.action.as_str(), |s| one_of(s, ACTIONS));
        for (i, f) in self.fields.iter().enumerate() {
            v.check(&format!("fields[{i}]"), &f.as_str(), |s| required_str(s));
        }
        v.finish()
    }
}

#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Deserialize)]
pub(crate) struct UpdatePermission {
    pub role: Option<String>,
    pub action: Option<String>,
    pub fields: Option<Vec<String>>,
    pub filters: Option<Option<Vec<Value>>>,
    pub checks: Option<Option<Vec<Value>>>,
}

impl Validate for UpdatePermission {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        if let Some(r) = &self.role {
            v.check("role", &r.as_str(), |s| required_str(s))
                .check("role", &r.as_str(), |s| max_length(s, NAME_MAX));
        }
        if let Some(a) = &self.action {
            v.check("action", &a.as_str(), |s| one_of(s, ACTIONS));
        }
        if let Some(fields) = &self.fields {
            for (i, f) in fields.iter().enumerate() {
                v.check(&format!("fields[{i}]"), &f.as_str(), |s| required_str(s));
            }
        }
        v.finish()
    }
}

// -- Fields --------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub(crate) struct CreateFieldInput {
    pub resource_id: Uuid,
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Vec<String>>,
    pub validations: Option<Vec<Value>>,
    pub generated_from: Option<Value>,
    pub relations: Option<Value>,
}

impl Validate for CreateFieldInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name.as_str(), |s| required_str(s))
            .check("name", &self.name.as_str(), |s| max_length(s, NAME_MAX))
            .check("name", &self.name.as_str(), |s| identifier(s))
            .check("type", &self.field_type.as_str(), |s| {
                one_of(s, FIELD_TYPES)
            });

        if self.field_type == "enum" {
            match &self.enum_values {
                Some(vals) if !vals.is_empty() => {
                    for (i, value) in vals.iter().enumerate() {
                        v.check(&format!("enum_values[{i}]"), &value.as_str(), |s| {
                            required_str(s)
                        });
                    }
                }
                _ => v.push(
                    "enum_values",
                    "required",
                    "must contain at least one value when type is `enum`",
                ),
            }
        }

        if self.field_type == "relation" {
            match self.relations.as_ref().and_then(Value::as_object) {
                Some(obj) => {
                    if obj.get("resource").and_then(Value::as_str).is_none() {
                        v.push(
                            "relations.resource",
                            "required",
                            "relations.resource is required for relation fields",
                        );
                    }
                    if obj.get("field").and_then(Value::as_str).is_none() {
                        v.push(
                            "relations.field",
                            "required",
                            "relations.field is required for relation fields",
                        );
                    }
                    if obj.get("type").and_then(Value::as_str).is_none() {
                        v.push(
                            "relations.type",
                            "required",
                            "relations.type is required for relation fields",
                        );
                    }
                }
                _ => v.push(
                    "relations",
                    "required",
                    "relations object is required when type is `relation`",
                ),
            }
        }

        if let Some(d) = &self.display_name {
            v.check("display_name", &d.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        if let Some(d) = &self.description {
            v.check("description", &d.as_str(), |s| max_length(s, LONG_TEXT_MAX));
        }
        if let Some(ct) = &self.content_type {
            v.check("content_type", &ct.as_str(), |s| {
                max_length(s, SHORT_TEXT_MAX)
            });
        }
        v.finish()
    }
}

#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Deserialize)]
pub(crate) struct UpdateFieldInput {
    #[serde(rename = "type")]
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    pub display_name: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub content_type: Option<Option<String>>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Vec<String>>,
    pub validations: Option<Vec<Value>>,
    pub generated_from: Option<Option<Value>>,
    pub relations: Option<Option<Value>>,
}

impl Validate for UpdateFieldInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        if let Some(t) = &self.field_type {
            v.check("type", &t.as_str(), |s| one_of(s, FIELD_TYPES));
        }
        v.finish()
    }
}

// -- Webhooks ------------------------------------------------------------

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
