use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// Body of `POST /v1/metadata/fields`.
///
/// `field_type` is deliberately `String`, not [`crate::enums::FieldType`] —
/// see the doc on [`crate::enums::FieldType`] for why. The wire key for
/// `field_type` is `type` (kept via `#[serde(rename)]`), and the wire key for
/// `is_unique` is `unique` (registries map this onto `db::CreateField.is_unique`).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateFieldInput {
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

/// Body of `PATCH /v1/metadata/fields/:id`.
///
/// `display_name`, `description`, `content_type`, `generated_from`, and
/// `relations` are nullable columns, so each needs the 3-state encoding from
/// [`crate::de::some`] to distinguish "leave unchanged" from "clear to
/// SQL NULL". `default_value`, `enum_values`, and `validations` are plain
/// `Option<T>` — the originals in `crates/server` never gave those a NULL
/// state, so this mirrors that rather than introducing new behavior.
#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateFieldInput {
    #[serde(rename = "type")]
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub display_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub description: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub content_type: Option<Option<String>>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Vec<String>>,
    pub validations: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub generated_from: Option<Option<Value>>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub relations: Option<Option<Value>>,
}
