//! The standard table row shape, shared across storage backends.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A row in the standard table shape: identity, timestamps, the soft-delete
/// marker, and the flexible `data` JSON blob.
///
/// The `sqlx::FromRow` derive is gated behind the `sqlx` feature so this type
/// stays usable on `wasm32` (where sqlx can't compile); the Postgres `db` crate
/// turns the feature on to `query_as` directly into it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "sqlx", derive(sqlx::FromRow))]
pub struct Record {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub data: Value,
}
