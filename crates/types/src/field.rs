use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::Patch;

/// Body of `POST /v1/metadata/fields`.
///
/// `field_type` is deliberately `String`, not [`crate::enums::FieldType`] —
/// see that type's doc for why. Wire key `type` maps to `field_type`, and
/// wire key `unique` maps to `db::CreateField.is_unique`.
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
/// `relations` are nullable columns, so each needs the 3-state encoding of
/// [`Patch`] to distinguish "leave unchanged" from "clear to SQL NULL".
/// `default_value`, `enum_values`, and `validations` are plain `Option<T>` —
/// the originals in `crates/server` never gave those a NULL state, so this
/// mirrors that rather than introducing new behavior.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateFieldInput {
    #[serde(rename = "type")]
    pub field_type: Option<String>,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    #[serde(default)]
    pub display_name: Patch<String>,
    #[serde(default)]
    pub description: Patch<String>,
    #[serde(default)]
    pub content_type: Patch<String>,
    pub default_value: Option<Value>,
    pub enum_values: Option<Vec<String>>,
    pub validations: Option<Vec<Value>>,
    #[serde(default)]
    pub generated_from: Patch<Value>,
    #[serde(default)]
    pub relations: Patch<Value>,
}

#[cfg(test)]
mod tests {
    use super::UpdateFieldInput;
    use crate::Patch;

    #[test]
    fn display_name_key_absent_is_unchanged() {
        let input: UpdateFieldInput = serde_json::from_str("{}").expect("deserializes");
        assert_eq!(input.display_name, Patch::Unchanged);
    }

    #[test]
    fn display_name_key_present_as_null_is_clear() {
        let input: UpdateFieldInput =
            serde_json::from_str(r#"{"display_name": null}"#).expect("deserializes");
        assert_eq!(input.display_name, Patch::Clear);
    }

    #[test]
    fn display_name_key_present_with_value_is_set() {
        let input: UpdateFieldInput =
            serde_json::from_str(r#"{"display_name": "Title"}"#).expect("deserializes");
        assert_eq!(input.display_name, Patch::Set("Title".to_owned()));
    }
}
