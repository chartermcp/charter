use schemars::JsonSchema;
use serde::Deserialize;

use crate::types::Patch;

/// Body of `POST /registry/resources`.
///
/// Booleans are `Option<bool>` so an absent key falls back to the column
/// default at write time (the caller `COALESCE`s to the SQL default) rather
/// than forcing every request to spell out `enabled: true` etc.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateResourceInput {
    pub name: String,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

/// Body of `PATCH /registry/resources/:id`.
///
/// Every field uses `Option<T>` so only the keys present in the request body
/// are applied to the row; `description` additionally needs the 3-state
/// encoding of [`Patch`] because it is nullable.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateResourceInput {
    #[serde(default)]
    pub description: Patch<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
    pub allow_anonymous_access: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::UpdateResourceInput;
    use crate::types::Patch;

    #[test]
    fn description_key_absent_is_unchanged() {
        let input: UpdateResourceInput = serde_json::from_str("{}").expect("deserializes");
        assert_eq!(input.description, Patch::Unchanged);
    }

    #[test]
    fn description_key_present_as_null_is_clear() {
        let input: UpdateResourceInput =
            serde_json::from_str(r#"{"description": null}"#).expect("deserializes");
        assert_eq!(input.description, Patch::Clear);
    }

    #[test]
    fn description_key_present_with_value_is_set() {
        let input: UpdateResourceInput =
            serde_json::from_str(r#"{"description": "hi"}"#).expect("deserializes");
        assert_eq!(input.description, Patch::Set("hi".to_owned()));
    }
}
