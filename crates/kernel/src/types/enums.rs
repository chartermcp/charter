use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The field types the registry understands.
///
/// The wire DTOs keep `field_type` as a `String` rather than using this enum:
/// serde would reject a bad value while parsing, and the resulting error would
/// point at the wrong place in the document. Parse at validation boundaries
/// with [`FieldType::parse`] / [`FromStr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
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

    /// The lowercase wire representation, e.g. `"datetime"`.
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

    /// How Postgres should compare a value of this type: the cast the filter
    /// and sort SQL builders apply.
    pub const fn sql_kind(self) -> SqlKind {
        match self {
            Self::Number => SqlKind::Number,
            Self::Boolean => SqlKind::Boolean,
            Self::Datetime | Self::Timestamp => SqlKind::Timestamp,
            Self::String | Self::Text | Self::Uuid | Self::Enum | Self::Relation | Self::Json => {
                SqlKind::Text
            }
        }
    }

    /// Parse a wire representation from [`FieldType::ALL`]. Returns `None` for
    /// anything else.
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

impl fmt::Display for FieldType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FieldType {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

/// How a field's values are compared in SQL.
///
/// Lives here rather than in `db` so `types` stays free of internal
/// dependencies; each consumer maps it onto its own column-kind type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlKind {
    Text,
    Number,
    Boolean,
    Timestamp,
}

/// The registry's permission-action vocabulary.
///
/// Five variants, not four: `config` (the TOML importer) accepts `import` as
/// a permission action alongside the CRUD verbs, while the HTTP metadata API
/// and the MCP tool surface accept only `create`/`read`/`update`/`delete`.
/// This type carries the union; each caller supplies its own allow-list
/// (e.g. `validation::rules::one_of(s, &["create", "read", "update",
/// "delete"])`) rather than relying on this enum to reject `import` for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Create,
    Read,
    Update,
    Delete,
    Import,
}

impl Action {
    /// The lowercase wire representation, e.g. `"create"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Read => "read",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Import => "import",
        }
    }

    /// Parse a wire representation (`create`, `read`, `update`, `delete`,
    /// `import`). Returns `None` for anything else.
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

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Action {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, FieldType, SqlKind};

    #[test]
    fn field_type_all_has_ten_entries() {
        assert_eq!(FieldType::ALL.len(), 10);
    }

    /// The exhaustive match is what forces a new variant to be given a SQL
    /// kind rather than silently inheriting one.
    #[test]
    fn every_field_type_has_a_sql_kind() {
        for s in FieldType::ALL {
            let variant = FieldType::parse(s).expect("parses");
            let expected = match variant {
                FieldType::Number => SqlKind::Number,
                FieldType::Boolean => SqlKind::Boolean,
                FieldType::Datetime | FieldType::Timestamp => SqlKind::Timestamp,
                FieldType::String
                | FieldType::Text
                | FieldType::Uuid
                | FieldType::Enum
                | FieldType::Relation
                | FieldType::Json => SqlKind::Text,
            };
            assert_eq!(variant.sql_kind(), expected, "{variant:?}");
        }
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

    #[test]
    fn field_type_display_matches_as_str() {
        assert_eq!(FieldType::Datetime.to_string(), "datetime");
    }

    #[test]
    fn field_type_from_str_parses_wire() {
        assert_eq!("uuid".parse::<FieldType>().ok(), Some(FieldType::Uuid));
        assert!("spaceship".parse::<FieldType>().is_err());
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
