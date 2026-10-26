//! Wire DTOs for Resource MCP mutation tools.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::service::dto::RecordOut;

/// Arguments for `create_record`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CreateRecordParams {
    /// Resource to create in, e.g. "contacts".
    pub table: String,
    /// Field values for the new record (JSON object of attribute names).
    pub attributes: Map<String, Value>,
}

/// Result of `create_record`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CreateRecordResult {
    /// Echo of the resource name.
    pub table: String,
    /// The created record.
    pub record: RecordOut,
}

/// Arguments for `update_record` (partial patch).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UpdateRecordParams {
    /// Resource to update in.
    pub table: String,
    /// UUID of the record to update.
    pub id: Uuid,
    /// Fields to change (JSON object). Omitted fields are left unchanged.
    pub attributes: Map<String, Value>,
}

/// Result of `update_record`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateRecordResult {
    /// Echo of the resource name.
    pub table: String,
    /// The updated record.
    pub record: RecordOut,
}

/// Arguments for `delete_record`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeleteRecordParams {
    /// Resource to delete from.
    pub table: String,
    /// UUID of the record to soft-delete.
    pub id: Uuid,
}

/// Result of `delete_record`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeleteRecordResult {
    /// Echo of the resource name.
    pub table: String,
    /// Echo of the requested id.
    pub id: Uuid,
    /// False when no live record had this id (missing or already deleted).
    pub deleted: bool,
}
