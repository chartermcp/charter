use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt, Result};

/// Sliding-window counter row. The handler scopes attempts by an opaque
/// `scope` string (e.g. `"token:alice@example.com"`) and the request IP.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenThrottleRow {
    pub id: Uuid,
    pub scope: String,
    pub ip: String,
    pub count: i32,
    #[serde(rename = "windowStart", alias = "window_start")]
    pub window_start: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Query builder over the `token_throttles` table.
#[derive(Clone)]
pub struct TokenThrottles {
    db: Arc<dyn Database>,
}

impl TokenThrottles {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Return the current row for `(scope, ip)`, if any.
    pub async fn find(&self, scope: &str, ip: &str) -> Result<Option<TokenThrottleRow>> {
        let rows = self
            .db
            .query_as::<TokenThrottleRow>(
                "SELECT to_jsonb(t) FROM metadata_token_throttles t \
                 WHERE t.scope = $1 AND t.ip = $2",
                &[json!(scope), json!(ip)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Atomically record a failed attempt: increment `count` if the window is
    /// still active, otherwise start a fresh window at `now`.
    pub async fn record_failure(
        &self,
        scope: &str,
        ip: &str,
        window_start_cutoff: DateTime<Utc>,
    ) -> Result<TokenThrottleRow> {
        // Single UPSERT so concurrent failures don't undercount.
        let rows = self
            .db
            .query_as::<TokenThrottleRow>(
                "WITH upserted AS (
                     INSERT INTO metadata_token_throttles (scope, ip, count, window_start)
                     VALUES ($1, $2, 1, now())
                     ON CONFLICT (scope, ip) DO UPDATE SET
                       count        = CASE
                                        WHEN metadata_token_throttles.window_start < $3::timestamptz
                                          THEN 1
                                        ELSE metadata_token_throttles.count + 1
                                      END,
                       window_start = CASE
                                        WHEN metadata_token_throttles.window_start < $3::timestamptz
                                          THEN now()
                                        ELSE metadata_token_throttles.window_start
                                      END,
                       updated_at   = now()
                     RETURNING *
                 )
                 SELECT to_jsonb(upserted) FROM upserted",
                &[json!(scope), json!(ip), json!(window_start_cutoff)],
            )
            .await?;

        rows.into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("UPSERT ... RETURNING produced no row".to_owned()).into())
    }

    /// Reset the counter for `(scope, ip)` after a successful auth.
    pub async fn clear(&self, scope: &str, ip: &str) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_token_throttles WHERE scope = $1 AND ip = $2 \
                 RETURNING to_jsonb(id)",
                &[json!(scope), json!(ip)],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }

    /// Sweep rows whose window has expired. Maintenance only — not required
    /// for correctness, since `record_failure` resets the window in-place.
    pub async fn purge_expired(&self, cutoff: DateTime<Utc>) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_token_throttles WHERE window_start < $1::timestamptz \
                 RETURNING to_jsonb(id)",
                &[json!(cutoff)],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}
