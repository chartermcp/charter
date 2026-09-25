use crate::types::limits::RetryPolicy;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::registry_config::{Error, Result};

/// Top-level config matching the Charter registry YAML format.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<Resource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<Permission>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub webhooks: Vec<Webhook>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub allow_anonymous_access: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldBinding>,
}

impl Resource {
    /// Equality used by [`crate::registry_config::diff::diff`] for the resource-level entry:
    /// compares only the resource's own attributes, since its bindings get
    /// their own `BindingEntry` diff.
    pub(crate) fn attrs_eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.description == other.description
            && self.enabled == other.enabled
            && self.read_only == other.read_only
            && self.allow_anonymous_access == other.allow_anonymous_access
    }
}

/// A reusable field definition. Per-resource rules (`required`, `sortable`,
/// …) live on the [`FieldBinding`] attaching this definition to a resource,
/// not here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Relation>,
}

/// Attaches a field definition (by name) onto a resource, carrying the
/// per-resource rules the old flat `Field` used to hold directly.
#[expect(clippy::struct_excessive_bools)] // mirrors the binding row 1:1 in YAML & DB
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FieldBinding {
    pub field: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub sortable: bool,
    #[serde(default)]
    pub searchable: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub default_value: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validations: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_from: Option<GeneratedFrom>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    String,
    Number,
    Boolean,
    Datetime,
    Timestamp,
    Json,
    Uuid,
    Text,
    Enum,
    Relation,
}

impl FieldType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Datetime => "datetime",
            Self::Timestamp => "timestamp",
            Self::Json => "json",
            Self::Uuid => "uuid",
            Self::Text => "text",
            Self::Enum => "enum",
            Self::Relation => "relation",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "string" => Self::String,
            "number" => Self::Number,
            "boolean" => Self::Boolean,
            "datetime" => Self::Datetime,
            "timestamp" => Self::Timestamp,
            "json" => Self::Json,
            "uuid" => Self::Uuid,
            "text" => Self::Text,
            "enum" => Self::Enum,
            "relation" => Self::Relation,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedFrom {
    // Accepts both spellings on the way in: YAML/TOML write `sourceField`
    // like the rest of the wire format, but `source_field` (snake_case) is
    // what `crate::registry::rules::check_binding_shape` requires in the stored
    // `generated_from` column — `crate::registry_config::convert` renders it that way on the
    // way out, and export reads it back through this alias.
    #[serde(alias = "source_field")]
    pub source_field: String,
    pub transform: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub resource: String,
    pub field: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    pub resource_name: String,
    pub role: String,
    pub action: Action,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Value>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Create,
    Read,
    Update,
    Delete,
    Import,
}

impl Action {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Read => "read",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Import => "import",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "create" => Self::Create,
            "read" => Self::Read,
            "update" => Self::Update,
            "delete" => Self::Delete,
            "import" => Self::Import,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub headers: Option<IndexMap<String, String>>,
    #[serde(default)]
    pub retry_config: Option<RetryConfig>,
    #[serde(default)]
    pub field_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RetryConfig {
    pub max_attempts: u32,
    pub backoff_multiplier: f64,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
}

impl Config {
    /// Range-check every webhook's `retryConfig`, returning the first value out
    /// of range as [`Error::WebhookRetryConfig`].
    ///
    /// `charter import config` calls this before writing, so a file asking for
    /// more attempts than the delivery job makes fails the import instead of
    /// being stored and silently clamped at run time.
    pub fn validate_webhooks(&self) -> Result<()> {
        self.webhooks
            .iter()
            .try_for_each(Webhook::validate_retry_config)
    }
}

impl Webhook {
    /// Range-check this webhook's `retryConfig` against `crate::types::limits`. A
    /// webhook with no `retryConfig` uses the delivery job's defaults and
    /// always passes.
    pub fn validate_retry_config(&self) -> Result<()> {
        let Some(retry_config) = &self.retry_config else {
            return Ok(());
        };
        match retry_config.policy().violations().into_iter().next() {
            Some(violation) => Err(Error::WebhookRetryConfig {
                webhook: self.name.clone(),
                field: violation.field,
                message: violation.message,
            }),
            None => Ok(()),
        }
    }
}

impl RetryConfig {
    /// This policy in the form the shared range check reads.
    #[must_use]
    pub const fn policy(&self) -> RetryPolicy {
        RetryPolicy {
            max_attempts: self.max_attempts,
            backoff_multiplier: self.backoff_multiplier,
            initial_delay_ms: self.initial_delay_ms,
            max_delay_ms: self.max_delay_ms,
        }
    }
}

const fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use crate::types::limits::MAX_WEBHOOK_ATTEMPTS;

    use super::{Config, RetryConfig, Webhook};

    fn webhook(retry_config: Option<RetryConfig>) -> Webhook {
        Webhook {
            name: "posts-to-slack".to_owned(),
            url: "https://hooks.example.com/posts".to_owned(),
            event_pattern: "posts.*".to_owned(),
            enabled: true,
            headers: None,
            retry_config,
            field_ids: None,
        }
    }

    fn config_with(retry_config: Option<RetryConfig>) -> Config {
        Config {
            webhooks: vec![webhook(retry_config)],
            ..Config::default()
        }
    }

    fn valid_retry_config() -> RetryConfig {
        RetryConfig {
            max_attempts: 5,
            backoff_multiplier: 2.0,
            initial_delay_ms: 1_000,
            max_delay_ms: 300_000,
        }
    }

    #[test]
    fn a_webhook_without_a_retry_config_is_accepted() {
        config_with(None).validate_webhooks().expect("no policy");
    }

    #[test]
    fn a_retry_config_inside_every_range_is_accepted() {
        config_with(Some(valid_retry_config()))
            .validate_webhooks()
            .expect("valid policy");
    }

    #[test]
    fn max_attempts_above_the_shared_cap_names_the_webhook_and_the_cap() {
        let err = config_with(Some(RetryConfig {
            max_attempts: MAX_WEBHOOK_ATTEMPTS + 1,
            ..valid_retry_config()
        }))
        .validate_webhooks()
        .expect_err("over the cap");

        let message = err.to_string();
        assert!(message.contains("posts-to-slack"), "{message}");
        assert!(message.contains("retry_config.max_attempts"), "{message}");
        assert!(
            message.contains(&MAX_WEBHOOK_ATTEMPTS.to_string()),
            "{message}"
        );
    }

    #[test]
    fn max_attempts_at_the_shared_cap_is_accepted() {
        config_with(Some(RetryConfig {
            max_attempts: MAX_WEBHOOK_ATTEMPTS,
            ..valid_retry_config()
        }))
        .validate_webhooks()
        .expect("the cap itself");
    }

    #[test]
    fn an_inverted_delay_range_is_refused() {
        let err = config_with(Some(RetryConfig {
            initial_delay_ms: 5_000,
            max_delay_ms: 1_000,
            ..valid_retry_config()
        }))
        .validate_webhooks()
        .expect_err("inverted delays");

        assert!(
            err.to_string().contains("retry_config.max_delay_ms"),
            "{err}"
        );
    }
}
