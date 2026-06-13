//! The standard table row shape.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A row in the standard table shape: identity, timestamps, the soft-delete
/// marker, and the flexible `data` JSON blob.
///
/// The `sqlx::FromRow` derive lets the native [`crate::Postgres`] backend
/// `query_as` directly into it.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Record {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub data: Value,
}
