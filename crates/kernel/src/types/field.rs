use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::types::Patch;

/// Body of `POST /registry/fields`. Defines a reusable field; per-resource
/// rules (`required`, `sortable`, …) live on the resource↔field binding, not
/// here.
///
/// `field_type` is deliberately `String`, not [`crate::types::enums::FieldType`] —
/// see that type's doc for why. Wire key `type` maps to `field_type`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateFieldInput {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<Vec<String>>,
    pub relations: Option<Value>,
}

/// Body of `PATCH /registry/fields/:id`.
///
/// `display_name`, `description`, `content_type`, and `relations` are
/// nullable columns, so each needs the 3-state encoding of [`Patch`] to
/// distinguish "leave unchanged" from "clear to SQL NULL". `enum_values`
/// stays a plain `Option<T>` — the original in `crates/server` never gave it
/// a NULL state, so this mirrors that rather than introducing new behavior.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateFieldInput {
    #[serde(rename = "type")]
    pub field_type: Option<String>,
    #[serde(default)]
    pub display_name: Patch<String>,
    #[serde(default)]
    pub description: Patch<String>,
    #[serde(default)]
    pub content_type: Patch<String>,
    pub enum_values: Option<Vec<String>>,
    #[serde(default)]
    pub relations: Patch<Value>,
}

#[cfg(test)]
mod tests {
    use super::UpdateFieldInput;
    use crate::types::Patch;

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
