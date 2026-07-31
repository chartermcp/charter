//! Charter registry config: parse the registry format (YAML or TOML), store it
//! in `resources` / `fields` / `permissions` / `webhooks`, and
//! reconstruct it back out.
//!
//! Schema/DDL lives in the `db` crate (`db::ensure_schema`); this crate is
//! purely the config ↔ database transport layer.
//!
//! See the crate-level README for the schema and usage examples.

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

mod convert;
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
    #[error("toml parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("toml serialize error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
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
    /// A resource/field/permission failed the shared shape checks in
    /// `registry::{Resources,Fields,Permissions}::validate_shape` (see the
    /// conversions in `crate::convert` and the call sites in `sync.rs`).
    ///
    /// This is deliberately *not* `#[error(transparent)]` over a bare
    /// `validation::ValidationErrors`. That type's own `Display` is just an
    /// error count (`"validation failed: {n} error(s)"` — see
    /// `crates/validation/src/error.rs`), which is fine for the HTTP path
    /// (the JSON:API body carries the per-field detail instead) but useless
    /// on its own at the CLI: `crates/cli/src/commands/import.rs` prints
    /// `config::Error` via `Display` with no other formatting, so a bare
    /// passthrough would surface only "validation failed: 1 error(s)" with
    /// no hint of *which* resource/field/permission, or *which* rule. `kind`
    /// and `name` say what failed; `details` (built by [`Error::validation`])
    /// lists every `field (code): message` so the rule violation is legible
    /// without a debugger.
    #[error("{kind} `{name}` failed validation: {details}")]
    Validation {
        kind: &'static str,
        name: String,
        details: String,
        #[source]
        source: validation::ValidationErrors,
    },
}

impl Error {
    /// Build [`Error::Validation`] from a `validate_shape` failure, tagging
    /// it with which config entity (`"resource"`/`"field"`/`"permission"`)
    /// and name it belongs to. Called from each `upsert_*` in `sync.rs`
    /// right after the matching `registry::*::validate_shape` call.
    fn validation(
        kind: &'static str,
        name: impl Into<String>,
        source: validation::ValidationErrors,
    ) -> Self {
        let details = source
            .errors
            .iter()
            .map(|e| format!("{} ({}): {}", e.field, e.code, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        Self::Validation {
            kind,
            name: name.into(),
            details,
            source,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Parse a YAML string into a `Config`. Both the flat and inline forms
/// documented in the registry README are accepted by the YAML deserializer
/// (any unknown fields are ignored).
pub fn from_yaml(s: &str) -> Result<Config> {
    Ok(serde_yaml_ng::from_str(s)?)
}

/// Parse a TOML string into a `Config`.
///
/// Accepts the same flat and inline forms as [`from_yaml`] (any unknown fields
/// are ignored). TOML has no `null`, so optional keys are omitted rather than
/// set null — every optional field defaults, so the two spellings are
/// equivalent.
pub fn from_toml(s: &str) -> Result<Config> {
    Ok(toml::from_str(s)?)
}

/// Read a config file from disk and parse it. A `.toml` extension selects the
/// TOML parser; everything else (`.yaml`, `.yml`, no extension) is YAML.
pub fn from_path<P: AsRef<Path>>(path: P) -> Result<Config> {
    let path = path.as_ref();
    let is_toml = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
    let s = std::fs::read_to_string(path)?;
    if is_toml {
        from_toml(&s)
    } else {
        from_yaml(&s)
    }
}

/// Serialize a `Config` back out to a YAML string.
pub fn to_yaml(cfg: &Config) -> Result<String> {
    Ok(serde_yaml_ng::to_string(cfg)?)
}

/// Serialize a `Config` back out to a TOML string.
///
/// The inverse of [`from_toml`], and the TOML half of what `charter export`
/// writes. TOML has no `null`, so the optional keys that YAML would emit as
/// `~` are omitted instead — [`from_toml`] defaults them back, so the round
/// trip still compares equal.
pub fn to_toml(cfg: &Config) -> Result<String> {
    Ok(toml::to_string_pretty(cfg)?)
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
    url: https://hooks.example.com/charter/posts
    eventPattern: posts.*
    enabled: true
    headers:
      X-Source: charter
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
            "charter"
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
    fn round_trips_through_toml() {
        let cfg = from_yaml(SAMPLE_YAML).expect("parse");
        let s = to_toml(&cfg).expect("serialize");
        let again = from_toml(&s).expect("reparse");
        assert_eq!(cfg, again);
    }

    /// The reference example exercises every optional key and nested table the
    /// schema has, so it is the case most likely to trip TOML's
    /// values-before-tables ordering rule.
    #[test]
    fn round_trips_the_reference_example_through_toml() {
        let cfg = from_yaml(include_str!("../../../examples/config.yaml")).expect("parse yaml");
        let s = to_toml(&cfg).expect("serialize");
        let again = from_toml(&s).expect("reparse");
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

    /// The two reference examples in `examples/` must describe the same
    /// registry — this is what keeps the TOML port honest.
    #[test]
    fn toml_example_matches_yaml_example() {
        let yaml = from_yaml(include_str!("../../../examples/config.yaml")).expect("parse yaml");
        let toml = from_toml(include_str!("../../../examples/config.toml")).expect("parse toml");
        assert_eq!(yaml, toml);
    }

    #[test]
    fn from_path_picks_parser_by_extension() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let yaml = from_path(dir.join("config.yaml")).expect("parse yaml path");
        let toml = from_path(dir.join("config.toml")).expect("parse toml path");
        assert!(!yaml.resources.is_empty());
        assert_eq!(yaml, toml);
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
