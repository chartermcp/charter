//! Brute-force throttle shared by the password-based auth handlers
//! (`/api/auth/token`, `/api/auth/sign-in/email`, `/api/auth/sign-up/email`).
//!
//! Sign-in and token: 5 **failures** per 15-minute window per `(scope, ip)`,
//! checked before password hashing. Each credential scope also has a
//! [`GLOBAL_IP`] bucket so rotating source IPs can't multiply the attempt
//! budget against one email.
//!
//! Sign-up adds a separate **per-IP attempt budget** ([`SIGNUP_IP_SCOPE`]) that
//! counts every attempt — success or failure — for any email. That caps
//! cross-address probing and mass creates from one IP. The per-email failure
//! buckets (`sign-up:{email}`) remain for hammering a single address.

use chrono::{DateTime, Utc};
use database::db::auth::TokenThrottles;

use super::error::AuthError;

/// Throttle window, in seconds (15 minutes).
pub(crate) const THROTTLE_WINDOW_SECS: i64 = 15 * 60;
pub(crate) const MAX_FAILED_ATTEMPTS: i32 = 5;

/// Scope for the sign-up per-IP attempt budget (independent of the email).
pub(crate) const SIGNUP_IP_SCOPE: &str = "sign-up";

/// Max sign-up attempts (success or failure, any email) per client IP per window.
pub(crate) const MAX_SIGNUP_ATTEMPTS_PER_IP: i32 = 20;

/// Sentinel IP bucket for a scope's global counter, kept alongside its
/// per-IP counter so rotating source IPs can't multiply the attempt budget.
pub(crate) const GLOBAL_IP: &str = "*";

/// Start of the current throttle window relative to `now`. Callers reuse the
/// result for both the pre-check and the later `record_failure` call so both
/// see the same cutoff.
pub(crate) fn window_cutoff(now: DateTime<Utc>) -> DateTime<Utc> {
    now - chrono::Duration::seconds(THROTTLE_WINDOW_SECS)
}

/// Reject with [`AuthError::RateLimited`] if `(scope, ip)` is already over
/// `max` for the current window.
pub(crate) async fn check_and_throttle_limit(
    throttles: &TokenThrottles,
    scope: &str,
    ip: &str,
    window_cutoff: DateTime<Utc>,
    max: i32,
) -> Result<(), AuthError> {
    if let Some(row) = throttles.find(scope, ip).await?
        && row.window_start >= window_cutoff
        && row.count >= max
    {
        return Err(rate_limited(retry_after(row.window_start)));
    }
    Ok(())
}

/// Reject with [`AuthError::RateLimited`] if `(scope, ip)` is already over
/// budget for the current window.
pub(crate) async fn check_and_throttle(
    throttles: &TokenThrottles,
    scope: &str,
    ip: &str,
    window_cutoff: DateTime<Utc>,
) -> Result<(), AuthError> {
    check_and_throttle_limit(throttles, scope, ip, window_cutoff, MAX_FAILED_ATTEMPTS).await
}

/// Rejects if either the per-IP or the [`GLOBAL_IP`] bucket for `scope` is
/// over budget.
pub(crate) async fn check_and_throttle_both(
    throttles: &TokenThrottles,
    scope: &str,
    ip: &str,
    window_cutoff: DateTime<Utc>,
) -> Result<(), AuthError> {
    check_and_throttle(throttles, scope, ip, window_cutoff).await?;
    check_and_throttle(throttles, scope, GLOBAL_IP, window_cutoff).await
}

/// Atomically reserve one sign-up attempt against the per-IP budget.
///
/// Increments first (UPSERT), then rejects with [`AuthError::RateLimited`] when
/// the new count is past [`MAX_SIGNUP_ATTEMPTS_PER_IP`]. Call **before** email
/// lookup, hashing, or user create so concurrent requests cannot exceed the
/// cap and a later throttle write cannot fail an already-created account.
pub(crate) async fn reserve_signup_ip_attempt(
    throttles: &TokenThrottles,
    ip: &str,
    window_cutoff: DateTime<Utc>,
) -> Result<(), AuthError> {
    let row = throttles.record_failure(SIGNUP_IP_SCOPE, ip, window_cutoff).await?;
    if row.count > MAX_SIGNUP_ATTEMPTS_PER_IP {
        return Err(rate_limited(retry_after(row.window_start)));
    }
    Ok(())
}

/// Records a failure in both the per-IP and the [`GLOBAL_IP`] bucket for
/// `scope`.
pub(crate) async fn record_failure_both(
    throttles: &TokenThrottles,
    scope: &str,
    ip: &str,
    window_cutoff: DateTime<Utc>,
) -> Result<(), AuthError> {
    throttles.record_failure(scope, ip, window_cutoff).await?;
    throttles.record_failure(scope, GLOBAL_IP, window_cutoff).await?;
    Ok(())
}

/// Clears both the per-IP and the [`GLOBAL_IP`] bucket for `scope`,
/// best-effort (mirrors the existing single-bucket `clear` callers).
pub(crate) async fn clear_both(throttles: &TokenThrottles, scope: &str, ip: &str) {
    drop(throttles.clear(scope, ip).await);
    drop(throttles.clear(scope, GLOBAL_IP).await);
}

/// Seconds until the current throttle window rolls over (minimum 1).
fn retry_after(window_start: DateTime<Utc>) -> i64 {
    let elapsed = (Utc::now() - window_start).num_seconds().max(0);
    (THROTTLE_WINDOW_SECS - elapsed).max(1)
}

fn rate_limited(retry_after_secs: i64) -> AuthError {
    // `.max(1)` guarantees a positive value, so the unsigned cast is safe.
    let secs = u64::try_from(retry_after_secs.max(1)).unwrap_or(1);
    AuthError::RateLimited { retry_after_secs: secs }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use chrono::Utc;
    use database::db::auth::{TokenThrottleRow, TokenThrottles};
    use database::db::{Database, DatabaseError, DatabaseResult, DbFilter, DbListQuery, Record, Transaction};
    use serde_json::Value;
    use uuid::Uuid;

    use super::{MAX_SIGNUP_ATTEMPTS_PER_IP, SIGNUP_IP_SCOPE, reserve_signup_ip_attempt, window_cutoff};
    use crate::services::auth::error::AuthError;

    #[derive(Default)]
    struct FakeThrottleDb {
        rows: Mutex<HashMap<(String, String), TokenThrottleRow>>,
    }

    fn unused() -> DatabaseError {
        DatabaseError::Internal("unused in throttle test double".to_owned())
    }

    #[async_trait::async_trait]
    impl Database for FakeThrottleDb {
        async fn ping(&self) -> DatabaseResult<()> {
            Err(unused())
        }

        async fn insert(&self, _table: &str, _data: &Value) -> DatabaseResult<Record> {
            Err(unused())
        }

        async fn get(&self, _table: &str, _id: Uuid, _scope: &[DbFilter]) -> DatabaseResult<Option<Record>> {
            Err(unused())
        }

        async fn list(&self, _table: &str, _query: &DbListQuery) -> DatabaseResult<Vec<Record>> {
            Err(unused())
        }

        async fn list_by_ids(&self, _table: &str, _ids: &[Uuid], _scope: &[DbFilter]) -> DatabaseResult<Vec<Record>> {
            Err(unused())
        }

        async fn count(&self, _table: &str, _filter: Option<&DbListQuery>) -> DatabaseResult<i64> {
            Err(unused())
        }

        async fn update(
            &self,
            _table: &str,
            _id: Uuid,
            _data: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            Err(unused())
        }

        async fn delete(&self, _table: &str, _id: Uuid, _scope: &[DbFilter]) -> DatabaseResult<bool> {
            Err(unused())
        }

        async fn scope_admits(&self, _candidate: &Value, _scope: &[DbFilter]) -> DatabaseResult<bool> {
            Err(unused())
        }

        async fn execute(&self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>> {
            let scope = params
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| DatabaseError::Internal("missing scope".to_owned()))?
                .to_owned();
            let ip = params
                .get(1)
                .and_then(Value::as_str)
                .ok_or_else(|| DatabaseError::Internal("missing ip".to_owned()))?
                .to_owned();
            let key = (scope.clone(), ip.clone());
            let mut rows = self.rows.lock().expect("rows lock");

            let out = if sql.contains("INSERT INTO metadata_token_throttles") {
                let now = Utc::now();
                let row = rows
                    .entry(key)
                    .and_modify(|row| {
                        row.count += 1;
                        row.updated_at = now;
                    })
                    .or_insert_with(|| TokenThrottleRow {
                        id: Uuid::new_v4(),
                        scope,
                        ip,
                        count: 1,
                        window_start: now,
                        updated_at: now,
                    })
                    .clone();
                Ok(vec![serde_json::to_value(row).expect("serialize row")])
            } else if sql.contains("SELECT to_jsonb(t) FROM metadata_token_throttles") {
                Ok(rows
                    .get(&key)
                    .map(|row| serde_json::to_value(row).expect("serialize row"))
                    .into_iter()
                    .collect())
            } else if sql.contains("DELETE FROM metadata_token_throttles") {
                let removed = rows.remove(&key);
                Ok(removed.map(|row| serde_json::json!(row.id)).into_iter().collect())
            } else {
                Err(DatabaseError::Internal(format!("unexpected sql: {sql}")))
            };
            drop(rows);
            out
        }

        async fn begin(&self) -> DatabaseResult<Box<dyn Transaction>> {
            Err(unused())
        }
    }

    fn throttles() -> TokenThrottles {
        TokenThrottles::new(Arc::new(FakeThrottleDb::default()))
    }

    async fn render_rate_limited(err: AuthError) -> (u16, Value) {
        use axum::response::IntoResponse;

        let response = err.into_response();
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body = serde_json::from_slice(&bytes).expect("json");
        (status, body)
    }

    #[tokio::test]
    async fn many_distinct_addresses_from_one_ip_hit_the_signup_cap() {
        let throttles = throttles();
        let cutoff = window_cutoff(Utc::now());
        let ip = "203.0.113.10";

        // Distinct emails would each have their own `sign-up:{email}` failure
        // bucket; the IP budget is keyed only on SIGNUP_IP_SCOPE + ip.
        for _ in 0..MAX_SIGNUP_ATTEMPTS_PER_IP {
            reserve_signup_ip_attempt(&throttles, ip, cutoff)
                .await
                .expect("attempt should reserve");
        }

        let err = reserve_signup_ip_attempt(&throttles, ip, cutoff)
            .await
            .expect_err("cap should trip after MAX_SIGNUP_ATTEMPTS_PER_IP attempts");
        assert!(matches!(err, AuthError::RateLimited { .. }));

        // A different IP is unaffected.
        reserve_signup_ip_attempt(&throttles, "198.51.100.1", cutoff)
            .await
            .expect("other IP still has budget");
    }

    #[tokio::test]
    async fn signup_ip_budget_429_is_identical_for_any_address() {
        use kernel::testing::TestResponse;
        use kernel::validation::codes;

        let throttles = throttles();
        let cutoff = window_cutoff(Utc::now());
        let ip = "203.0.113.20";

        for _ in 0..MAX_SIGNUP_ATTEMPTS_PER_IP {
            reserve_signup_ip_attempt(&throttles, ip, cutoff)
                .await
                .expect("reserve");
        }

        // Reserve does not take an email; taken vs new addresses share this path.
        let err_a = reserve_signup_ip_attempt(&throttles, ip, cutoff)
            .await
            .expect_err("over budget");
        let err_b = reserve_signup_ip_attempt(&throttles, ip, cutoff)
            .await
            .expect_err("over budget again");

        let (status_a, body_a) = render_rate_limited(err_a).await;
        let (status_b, body_b) = render_rate_limited(err_b).await;
        assert_eq!(status_a, 429);
        assert_eq!(status_a, status_b);
        assert_eq!(body_a, body_b);
        TestResponse::new(status_a, body_a)
            .assert_error_code(codes::RATE_LIMITED)
            .assert_json_missing_path("errors.0.source");
        assert_eq!(SIGNUP_IP_SCOPE, "sign-up");
    }

    #[tokio::test]
    async fn concurrent_reserves_cannot_exceed_the_signup_cap() {
        let throttles = throttles();
        let cutoff = window_cutoff(Utc::now());
        let ip = "203.0.113.30";
        let extra = 40i32;
        let total = usize::try_from(MAX_SIGNUP_ATTEMPTS_PER_IP + extra).expect("total fits usize");

        let mut joins = Vec::with_capacity(total);
        for _ in 0..total {
            let throttles = throttles.clone();
            joins.push(tokio::spawn(async move {
                reserve_signup_ip_attempt(&throttles, ip, cutoff).await
            }));
        }

        let mut ok = 0i32;
        let mut limited = 0i32;
        for join in joins {
            match join.await.expect("task") {
                Ok(()) => ok += 1,
                Err(AuthError::RateLimited { .. }) => limited += 1,
                Err(other) => panic!("unexpected error: {other}"),
            }
        }

        assert_eq!(ok, MAX_SIGNUP_ATTEMPTS_PER_IP);
        assert_eq!(limited, extra);
    }
}
