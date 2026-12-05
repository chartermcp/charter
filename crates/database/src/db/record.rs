//! The standard table row shape.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A row in the standard table shape: identity, timestamps, the soft-delete
/// marker, and the flexible `data` JSON blob.
///
/// `sqlx::FromRow` lets the native [`crate::db::Postgres`] backend `query_as`
/// directly into it.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Record {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub data: Value,
}

/// One parent row from a resource read, plus each include in plan order.
/// To-one joins contribute zero or one record; to-many contributes many.
#[derive(Debug, Clone)]
pub struct ReadRow {
    pub record: Record,
    pub included: Vec<Vec<Record>>,
}

/// Page returned by a resource read. `total` is the unpaged match count for a
/// list, and the number of rows for a show.
#[derive(Debug, Clone)]
pub struct ReadPage {
    pub rows: Vec<ReadRow>,
    pub total: i64,
}
