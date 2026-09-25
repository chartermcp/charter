use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::types::Patch;

/// Body of `POST /registry/permissions`.
///
/// `action` is deliberately `String`, not [`crate::types::enums::Action`] — see the
/// doc on [`crate::types::enums::Action`] for why (each caller enforces its own,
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

/// Body of `PATCH /registry/permissions/:id`.
///
/// `filters` and `checks` are nullable columns, so each needs the 3-state
/// encoding of [`Patch`] to distinguish "leave unchanged" from "clear to
/// SQL NULL".
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdatePermissionInput {
    pub role: Option<String>,
    pub action: Option<String>,
    pub fields: Option<Vec<String>>,
    #[serde(default)]
    pub filters: Patch<Vec<Value>>,
    #[serde(default)]
    pub checks: Patch<Vec<Value>>,
}
