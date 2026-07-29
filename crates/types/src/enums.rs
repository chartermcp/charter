use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The registry's field-type vocabulary.
///
/// Kept as a closed enum for callers that want typed matching (e.g. the
/// config importer, MCP tool schemas). The wire DTOs in this crate
/// (`CreateFieldInput`/`UpdateFieldInput`) deliberately keep `field_type` as
/// a plain `String` instead of this enum, and that is not an oversight.
///
/// A serde-level enum rejects an unknown `type` value during *deserialization*,
/// before the `Valid` extractor's `Validator`/`one_of` path ever runs — and
/// that changes which JSON:API error pointer comes back. `one_of` failures go
/// through `validation::error::field_to_pointer`, which turns the field name
/// `"type"` we pass to `Validator::check` into `/data/attributes/type`. A
/// serde rejection instead goes through `classify_data_error` →
/// `path_to_pointer("type")`, producing the bare `/type`. The test suite
/// pins the former: `tests/tests/metadata_registry.rs:465` asserts
/// `source.pointer == "/data/attributes/type"` for an invalid field type, and
/// `:621` asserts the same shape for an invalid permission `action`. Keeping
/// `field_type`/`action` as `String` and validating with [`Self::ALL`] /
/// the caller's own allow-list is what keeps that pointer correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    /// The allow-list checked by `validation::rules::one_of` at the wire
    /// layer. Order matches the historical `FIELD_TYPES` const in
    /// `crates/server/src/handlers/metadata/inputs.rs` so error messages
    /// ("must be one of: ...") don't shuffle between releases.
    pub const ALL: &'static [&'static str] = &[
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

/// The registry's permission-action vocabulary.
///
/// Five variants, not four: `config` (the YAML importer) accepts `import` as
/// a permission action alongside the CRUD verbs, while the HTTP metadata API
/// and the MCP tool surface accept only `create`/`read`/`update`/`delete`.
/// This type carries the union; each caller supplies its own allow-list
/// (e.g. `validation::rules::one_of(s, &["create", "read", "update",
/// "delete"])`) rather than relying on this enum to reject `import` for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

#[cfg(test)]
mod tests {
    use super::{Action, FieldType};

    #[test]
    fn field_type_all_has_ten_entries() {
        assert_eq!(FieldType::ALL.len(), 10);
    }

    #[test]
    fn field_type_all_entries_parse() {
        for s in FieldType::ALL {
            assert!(FieldType::parse(s).is_some(), "failed to parse {s}");
        }
    }

    #[test]
    fn field_type_round_trips() {
        for s in FieldType::ALL {
            let parsed = FieldType::parse(s).expect("parses");
            assert_eq!(parsed.as_str(), *s);
        }
    }

    #[test]
    fn field_type_rejects_unknown() {
        assert_eq!(FieldType::parse("spaceship"), None);
    }

    const ACTION_ALL: &[&str] = &["create", "read", "update", "delete", "import"];

    #[test]
    fn action_all_entries_parse() {
        for s in ACTION_ALL {
            assert!(Action::parse(s).is_some(), "failed to parse {s}");
        }
    }

    #[test]
    fn action_round_trips() {
        for s in ACTION_ALL {
            let parsed = Action::parse(s).expect("parses");
            assert_eq!(parsed.as_str(), *s);
        }
    }

    #[test]
    fn action_rejects_unknown() {
        assert_eq!(Action::parse("frobnicate"), None);
    }
}
