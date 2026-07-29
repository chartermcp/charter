use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// Body of `POST /v1/metadata/permissions`.
///
/// `action` is deliberately `String`, not [`crate::enums::Action`] — see the
/// doc on [`crate::enums::Action`] for why (each caller enforces its own,
/// narrower allow-list at the wire layer).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreatePermissionInput {
    pub resource_id: Uuid,
    pub role: String,
    pub action: String,
    #[serde(default)]
    pub fields: Vec<String>,
    pub filters: Option<Vec<Value>>,
    pub checks: Option<Vec<Value>>,
}

/// Body of `PATCH /v1/metadata/permissions/:id`.
///
/// `filters` and `checks` are nullable columns, so each needs the 3-state
/// encoding from [`crate::de::some`] to distinguish "leave unchanged" from
/// "clear to SQL NULL".
#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdatePermissionInput {
    pub role: Option<String>,
    pub action: Option<String>,
    pub fields: Option<Vec<String>>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub filters: Option<Option<Vec<Value>>>,
    #[serde(default, deserialize_with = "crate::de::some")]
    pub checks: Option<Option<Vec<Value>>>,
}
