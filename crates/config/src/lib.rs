//! Snaapi registry config: parse the YAML registry format, store it in
//! `resources` / `fields` / `permissions` / `webhooks`, and
//! reconstruct it back out.
//!
//! Schema/DDL lives in the `db` crate (`db::ensure_schema`); this crate is
//! purely the YAML ↔ database transport layer.
//!
//! See the crate-level README for the YAML schema and usage examples.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

use std::path::Path;

use uuid::Uuid;

mod export;
mod sync;
pub mod types;

pub use export::{export, export_yaml};
pub use sync::{delete_resource, delete_webhook, import};
pub use types::*;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("yaml parse error: {0}")]
    Yaml(#[from] serde_yaml_ng::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("field references unknown resource: {0}")]
    UnknownResource(String),
    #[error("unknown field type stored in db: {0}")]
    UnknownFieldType(String),
    #[error("unknown action stored in db: {0}")]
    UnknownAction(String),
    #[error("{table} row points to missing resource id {resource_id}")]
    DanglingForeignKey {
        table: &'static str,
        resource_id: Uuid,
    },
    #[error(transparent)]
    Db(#[from] db::Error),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Parse a YAML string into a `Config`. Both the flat and inline forms
/// documented in the registry README are accepted by the YAML deserializer
/// (any unknown fields are ignored).
pub fn from_yaml(s: &str) -> Result<Config> {
    Ok(serde_yaml_ng::from_str(s)?)
}

/// Read a YAML file from disk and parse it.
pub fn from_path<P: AsRef<Path>>(path: P) -> Result<Config> {
    let s = std::fs::read_to_string(path)?;
    from_yaml(&s)
}

/// Serialize a `Config` back out to a YAML string.
pub fn to_yaml(cfg: &Config) -> Result<String> {
    Ok(serde_yaml_ng::to_string(cfg)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SAMPLE_YAML: &str = r#"
resources:
  - name: posts
    description: "Blog posts"
    enabled: true
  - name: users
    description: "User profiles"
    readOnly: true

fields:
  - resourceName: posts
    name: title
    type: string
    required: true
    sortable: true
    searchable: true
    defaultValue: "Untitled"
    validations:
      - { rule: minLength, value: 3 }
      - { rule: maxLength, value: 200 }
  - resourceName: posts
    name: status
    type: enum
    required: true
    enumValues: [draft, review, published]
  - resourceName: posts
    name: author_id
    type: relation
    required: true
    relations:
      resource: users
      field: id
      type: many-to-one
      name: author

permissions:
  - resourceName: posts
    role: public
    action: read
    fields: [id, title]
    filters:
      - { field: status, operator: eq, value: published }
  - resourceName: posts
    role: user
    action: create
    fields: [title, status, author_id]
    checks:
      - { field: author_id, operator: eq, claim: id }

webhooks:
  - name: posts-to-slack
    url: https://hooks.example.com/snaapi/posts
    eventPattern: posts.*
    enabled: true
    headers:
      X-Source: snaapi
    retryConfig:
      maxAttempts: 5
      backoffMultiplier: 2
      initialDelayMs: 1000
      maxDelayMs: 300000
"#;

    #[test]
    fn parses_sample_yaml() {
        let cfg = from_yaml(SAMPLE_YAML).expect("parse");

        assert_eq!(cfg.resources.len(), 2);
        assert_eq!(cfg.resources[0].name, "posts");
        assert!(cfg.resources[1].read_only);

        assert_eq!(cfg.fields.len(), 3);
        let title = &cfg.fields[0];
        assert_eq!(title.name, "title");
        assert_eq!(title.ty, FieldType::String);
        assert!(title.required);
        assert_eq!(title.default_value, json!("Untitled"));
        assert_eq!(title.validations.len(), 2);

        let status = &cfg.fields[1];
        assert_eq!(status.ty, FieldType::Enum);
        assert_eq!(status.enum_values, vec!["draft", "review", "published"]);

        let author = &cfg.fields[2];
        let rel = author.relations.as_ref().expect("relations");
        assert_eq!(rel.resource, "users");
        assert_eq!(rel.ty, "many-to-one");

        assert_eq!(cfg.permissions.len(), 2);
        assert_eq!(cfg.permissions[0].action, Action::Read);
        assert_eq!(cfg.permissions[1].action, Action::Create);
        assert_eq!(cfg.permissions[1].checks.len(), 1);

        let wh = &cfg.webhooks[0];
        assert_eq!(wh.event_pattern, "posts.*");
        assert_eq!(
            wh.headers.as_ref().unwrap().get("X-Source").unwrap(),
            "snaapi"
        );
        assert_eq!(wh.retry_config.as_ref().unwrap().max_attempts, 5);
    }

    #[test]
    fn round_trips_through_yaml() {
        let cfg = from_yaml(SAMPLE_YAML).expect("parse");
        let s = to_yaml(&cfg).expect("serialize");
        let again = from_yaml(&s).expect("reparse");
        assert_eq!(cfg, again);
    }

    #[test]
    fn defaults_apply_when_keys_missing() {
        let yaml = r"
resources:
  - name: posts
";
        let cfg = from_yaml(yaml).expect("parse");
        let r = &cfg.resources[0];
        assert!(r.enabled, "enabled defaults to true");
        assert!(!r.read_only);
        assert!(!r.allow_anonymous_access);
        assert!(r.description.is_none());
    }

    #[test]
    fn empty_config_parses() {
        let cfg = from_yaml("").expect("parse");
        assert!(cfg.resources.is_empty());
        assert!(cfg.fields.is_empty());
        assert!(cfg.permissions.is_empty());
        assert!(cfg.webhooks.is_empty());
    }

    #[test]
    fn webhook_null_fields_parse() {
        let yaml = r#"
webhooks:
  - name: catch-all
    url: https://audit.example
    eventPattern: "*"
    enabled: false
    headers: null
    retryConfig: null
    fieldIds: null
"#;
        let cfg = from_yaml(yaml).expect("parse");
        let w = &cfg.webhooks[0];
        assert!(w.headers.is_none());
        assert!(w.retry_config.is_none());
        assert!(w.field_ids.is_none());
    }
}
