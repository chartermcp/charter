use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::types::Patch;

/// Body of `POST /registry/resources/:resource/fields`, binding an existing
/// field definition onto a resource with per-resource rules.
///
/// `field` is the definition's id or name. Wire key `unique` maps to
/// `db::AttachField.is_unique`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AttachFieldInput {
    pub field: String,
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    pub default_value: Option<Value>,
    pub validations: Option<Vec<Value>>,
    pub generated_from: Option<Value>,
}

/// Body of `PATCH /registry/resources/:resource/fields/:field`.
///
/// `field` is the definition's id or name. `generated_from` is a nullable
/// column, so it needs the 3-state encoding of [`Patch`] to distinguish
/// "leave unchanged" from "clear to SQL NULL"; the other rules are plain
/// `Option<T>`, mirroring the original binding update behavior.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateResourceFieldInput {
    pub required: Option<bool>,
    pub sortable: Option<bool>,
    pub searchable: Option<bool>,
    pub unique: Option<bool>,
    pub default_value: Option<Value>,
    pub validations: Option<Vec<Value>>,
    #[serde(default)]
    pub generated_from: Patch<Value>,
}
