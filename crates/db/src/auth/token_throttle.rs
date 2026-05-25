use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};

use crate::Result;

/// Sliding-window counter row. The handler scopes attempts by an opaque
/// `scope` string (e.g. `"token:alice@example.com"`) and the request IP.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct TokenThrottleRow {
    pub id: uuid::Uuid,
    pub scope: String,
    pub ip: String,
    pub count: i32,
    #[serde(rename = "windowStart")]
    pub window_start: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

const SELECT_COLS: &str = "id, scope, ip, count, window_start, updated_at";

#[derive(Debug, Clone)]
pub struct TokenThrottles {
    pool: PgPool,
}

impl TokenThrottles {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Return the current row for `(scope, ip)`, if any.
    pub async fn find(&self, scope: &str, ip: &str) -> Result<Option<TokenThrottleRow>> {
        let row = sqlx::query_as::<_, TokenThrottleRow>(AssertSqlSafe(format!(
            "SELECT {SELECT_COLS} FROM token_throttles
             WHERE scope = $1 AND ip = $2"
        )))
        .bind(scope)
        .bind(ip)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Atomically record a failed attempt. If the window is still active,
    /// increment `count`; otherwise start a fresh window at `now`. Returns
    /// the row after the upsert so callers can decide whether to rate-limit.
    pub async fn record_failure(
        &self,
        scope: &str,
        ip: &str,
        window_start_cutoff: DateTime<Utc>,
    ) -> Result<TokenThrottleRow> {
        // `window_start` is reset whenever the previous window has rolled
        // past the cutoff. Implemented with a single UPSERT so concurrent
        // failures don't undercount.
        let row = sqlx::query_as::<_, TokenThrottleRow>(AssertSqlSafe(format!(
            "INSERT INTO token_throttles (scope, ip, count, window_start)
             VALUES ($1, $2, 1, now())
             ON CONFLICT (scope, ip) DO UPDATE SET
               count        = CASE
                                WHEN token_throttles.window_start < $3
                                  THEN 1
                                ELSE token_throttles.count + 1
                              END,
               window_start = CASE
                                WHEN token_throttles.window_start < $3
                                  THEN now()
                                ELSE token_throttles.window_start
                              END,
               updated_at   = now()
             RETURNING {SELECT_COLS}"
        )))
        .bind(scope)
        .bind(ip)
        .bind(window_start_cutoff)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// Reset the counter for `(scope, ip)` after a successful auth.
    pub async fn clear(&self, scope: &str, ip: &str) -> Result<u64> {
        let result = sqlx::query("DELETE FROM token_throttles WHERE scope = $1 AND ip = $2")
            .bind(scope)
            .bind(ip)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }

    /// Sweep rows whose window has already expired. Maintenance helper —
    /// not required for correctness because `record_failure` resets the
    /// window in-place.
    pub async fn purge_expired(&self, cutoff: DateTime<Utc>) -> Result<u64> {
        let result = sqlx::query("DELETE FROM token_throttles WHERE window_start < $1")
            .bind(cutoff)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }
}
