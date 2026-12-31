//! A relation field's link to another resource, as stored in `fields.relations`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// Doc comments on the enums would leak into the MCP schema...
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RelationKind {
    #[default]
    ManyToOne,
    OneToOne,
    OneToMany,
    ManyToMany,
}

impl RelationKind {
    const ALL: [Self; 4] = [Self::ManyToOne, Self::OneToOne, Self::OneToMany, Self::ManyToMany];

    /// The stored spelling of this kind.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ManyToOne => "many-to-one",
            Self::OneToOne => "one-to-one",
            Self::OneToMany => "one-to-many",
            Self::ManyToMany => "many-to-many",
        }
    }

    /// Whether this side of the relation holds more than one record.
    #[must_use]
    pub fn is_to_many(self) -> bool {
        matches!(self, Self::OneToMany | Self::ManyToMany)
    }

    /// Read a current-shape kind spelling, or `None` when it is unknown.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }

    /// Read the kind of a stored relation, including the legacy `cardinality` key and values.
    #[must_use]
    pub fn from_stored(value: &Value) -> Option<Self> {
        match stored(value, "type").or_else(|| stored(value, "cardinality"))? {
            "to-one" => Some(Self::ManyToOne),
            "to-many" => Some(Self::OneToMany),
            raw => Self::parse(raw),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OnDelete {
    #[default]
    Cascade,
    Restrict,
    None,
}

impl OnDelete {
    const ALL: [Self; 3] = [Self::Cascade, Self::Restrict, Self::None];

    /// The stored spelling of this delete rule.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cascade => "cascade",
            Self::Restrict => "restrict",
            Self::None => "none",
        }
    }

    /// Read a stored delete-rule spelling, or `None` when it is unknown.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|on_delete| on_delete.as_str() == raw)
    }
}

/// A relation field's link to another resource.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct Relation {
    /// The name of the target resource, or `auth_users`.
    pub resource: String,
    /// How many records each side of the relation may point at.
    #[serde(rename = "type")]
    pub kind: RelationKind,
    /// An optional alias for the relation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What happens to dependents on delete. Defaults to `cascade`.
    #[serde(rename = "onDelete", skip_serializing_if = "Option::is_none")]
    pub on_delete: Option<OnDelete>,
}

impl Relation {
    /// Read a stored relation, including the legacy keys.
    ///
    /// Accepts `target` and `cardinality`, which deserializing refuses.
    #[must_use]
    pub fn from_stored(value: &Value) -> Option<Self> {
        Some(Self {
            resource: stored(value, "resource")
                .or_else(|| stored(value, "target"))?
                .to_string(),
            kind: RelationKind::from_stored(value)?,
            name: stored(value, "name")
                .filter(|name| !name.is_empty())
                .map(str::to_string),
            on_delete: stored(value, "onDelete").and_then(OnDelete::parse),
        })
    }

    /// Rewrite a stored relation in the current shape. Values that cannot be read are kept as is.
    #[must_use]
    pub fn normalize(value: Value) -> Value {
        Self::from_stored(&value).map_or(value, |relation| relation.to_value())
    }

    /// Serialize this relation in the current stored shape.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!(self)
    }
}

fn stored<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}
