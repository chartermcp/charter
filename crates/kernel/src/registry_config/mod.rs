//! Charter registry config: parse the registry format (YAML or TOML), store it
//! in `resources` / `fields` / `permissions` / `webhooks`, and reconstruct it
//! back out.
//!
//! Schema/DDL lives in the `db` crate (`crate::db::migrate`); this crate is purely
//! the config ↔ database transport layer.

use std::path::Path;

use uuid::Uuid;

mod convert;
mod diff;
mod export;
mod pool_sql;
mod references;
mod store;
mod sync;
mod telemetry;
pub mod types;

pub use self::types::*;
pub use diff::{
    BindingEntry, Change, Counts, Diff, Entry, ImportReport, OutcomeCounts, PermissionEntry,
    PruneReport, ReconcileReport, configs_equivalent, diff,
};
pub use references::{UndeclaredReferences, check_resource_references};
pub use store::Store;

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
    #[error("resource-scoped entry references unknown resource: {0}")]
    UnknownResource(String),
    #[error("binding references unknown field: {0}")]
    UnknownField(String),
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
    Db(#[from] crate::db::Error),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    /// A resource/field/permission failed the shared shape checks in
    /// `crate::registry::{Resources,Fields,Permissions}::validate_shape`. `kind`/`name`
    /// say what failed; `details` (built by [`Error::validation`]) lists every
    /// `field (code): message`, since the CLI prints this error via `Display`
    /// with no other formatting.
    #[error("{kind} `{name}` failed validation: {details}")]
    Validation {
        kind: &'static str,
        name: String,
        details: String,
        #[source]
        source: crate::validation::ValidationErrors,
    },
    /// A `webhooks[].retryConfig` value is out of the range the delivery job
    /// honours, checked against [`crate::types::limits`] by
    /// [`Config::validate_webhooks`]. Names the webhook, since a file may
    /// carry several.
    #[error("webhook `{webhook}` retry config is invalid: {field} {message}")]
    WebhookRetryConfig {
        webhook: String,
        field: &'static str,
        message: String,
    },
    /// A binding or permission names a resource or field the same file does
    /// not declare. `details` is one line per offender.
    #[error(transparent)]
    UndeclaredReferences(#[from] UndeclaredReferences),
    /// A field definition slated for removal is still attached to a resource.
    #[error("field `{name}` is bound to {count} resource(s); detach it first")]
    FieldStillBound { name: String, count: u64 },
}

impl Error {
    /// Builds [`Error::Validation`] from a `validate_shape` failure, tagged
    /// with the entity kind and name it belongs to.
    fn validation(
        kind: &'static str,
        name: impl Into<String>,
        source: crate::validation::ValidationErrors,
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

    /// True when Postgres has not created the registry tables yet (`42P01`).
    /// Preview treats that as an empty live registry rather than failing.
    #[must_use]
    pub fn is_undefined_table(&self) -> bool {
        match self {
            Self::Sqlx(sqlx::Error::Database(err)) => err.code().as_deref() == Some("42P01"),
            Self::Db(err) => {
                let message = err.to_string();
                message.contains("42P01") || message.contains("undefined_table")
            }
            Self::Sqlx(_)
            | Self::Io(_)
            | Self::Yaml(_)
            | Self::Toml(_)
            | Self::TomlSerialize(_)
            | Self::Json(_)
            | Self::UnknownResource(_)
            | Self::UnknownField(_)
            | Self::UnknownFieldType(_)
            | Self::UnknownAction(_)
            | Self::DanglingForeignKey { .. }
            | Self::Validation { .. }
            | Self::WebhookRetryConfig { .. }
            | Self::UndeclaredReferences(_)
            | Self::FieldStillBound { .. } => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Parse a YAML string into a `Config`. Unknown fields are ignored.
pub fn from_yaml(s: &str) -> Result<Config> {
    Ok(serde_yaml_ng::from_str(s)?)
}

/// Parse a TOML string into a `Config`.
///
/// Accepts the same shape as [`from_yaml`]. TOML has no `null`, so optional
/// keys are omitted rather than set null; every optional field defaults, so
/// the two spellings are equivalent.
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
/// TOML has no `null`, so the optional keys YAML would emit as `~` are
/// omitted instead — [`from_toml`] defaults them back on the way in.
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
    fields:
      - field: title
        required: true
        sortable: true
        searchable: true
        defaultValue: "Untitled"
        validations:
          - { rule: minLength, value: 3 }
          - { rule: maxLength, value: 200 }
      - field: status
        required: true
      - field: author_id
        required: true
  - name: users
    description: "User profiles"
    readOnly: true

fields:
  - name: title
    type: string
  - name: status
    type: enum
    enumValues: [draft, review, published]
  - name: author_id
    type: relation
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

        let status = &cfg.fields[1];
        assert_eq!(status.ty, FieldType::Enum);
        assert_eq!(status.enum_values, vec!["draft", "review", "published"]);

        let author = &cfg.fields[2];
        let rel = author.relations.as_ref().expect("relations");
        assert_eq!(rel.resource, "users");
        assert_eq!(rel.ty, "many-to-one");

        assert_eq!(cfg.resources[0].fields.len(), 3);
        let title_binding = &cfg.resources[0].fields[0];
        assert_eq!(title_binding.field, "title");
        assert!(title_binding.required);
        assert_eq!(title_binding.default_value, json!("Untitled"));
        assert_eq!(title_binding.validations.len(), 2);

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

    /// Exercises every optional key and nested table, the case most likely to
    /// trip TOML's values-before-tables ordering rule.
    #[test]
    fn round_trips_the_reference_example_through_toml() {
        let cfg = from_yaml(include_str!("../../../../examples/config.yaml")).expect("parse yaml");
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

    /// The two reference examples in `examples/` must describe the same registry.
    #[test]
    fn toml_example_matches_yaml_example() {
        let yaml = from_yaml(include_str!("../../../../examples/config.yaml")).expect("parse yaml");
        let toml = from_toml(include_str!("../../../../examples/config.toml")).expect("parse toml");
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
