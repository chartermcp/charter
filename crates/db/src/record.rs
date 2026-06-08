//! The standard table row shape, shared across storage backends.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A row in the standard table shape: identity, timestamps, the soft-delete
/// marker, and the flexible `data` JSON blob.
///
/// The `sqlx::FromRow` derive lets the native [`crate::Postgres`] backend
/// `query_as` directly into it; the `cloudflare` backend builds it from a
/// `tokio_postgres::Row` via [`Record::from_row`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "sqlx", derive(sqlx::FromRow))]
pub struct Record {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub data: Value,
}

#[cfg(feature = "cloudflare")]
impl Record {
    /// Map a `tokio_postgres::Row` carrying the five standard columns into a
    /// `Record`. The Cloudflare backend always selects them by name in this
    /// order, so column-name lookups are stable. (The sqlx backend uses the
    /// `FromRow` derive above instead.)
    pub(crate) fn from_row(row: &tokio_postgres::Row) -> Self {
        Self {
            id: row.get("id"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
            deleted_at: row.get("deleted_at"),
            data: row.get("data"),
        }
    }
}
