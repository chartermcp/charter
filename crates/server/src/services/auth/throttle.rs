//! Brute-force throttle shared by the two password-based token exchanges
//! (`/api/auth/token`, `/api/admin/dev-token`): 5 failures per 15-minute
//! window per `(scope, ip)`, checked before password hashing so a locked-out
//! attacker can't burn argon2 cycles trying.

use chrono::{DateTime, Utc};
use db::auth::TokenThrottles;

use super::error::AuthError;

/// Throttle window, in seconds (15 minutes).
pub(crate) const THROTTLE_WINDOW_SECS: i64 = 15 * 60;
pub(crate) const MAX_FAILED_ATTEMPTS: i32 = 5;

/// Start of the current throttle window relative to `now`. Callers reuse the
/// result for both the pre-check and the later `record_failure` call so both
/// see the same cutoff.
pub(crate) fn window_cutoff(now: DateTime<Utc>) -> DateTime<Utc> {
    now - chrono::Duration::seconds(THROTTLE_WINDOW_SECS)
}

/// Reject with [`AuthError::RateLimited`] if `(scope, ip)` is already over
/// budget for the current window.
pub(crate) async fn check_and_throttle(
    throttles: &TokenThrottles,
    scope: &str,
    ip: &str,
    window_cutoff: DateTime<Utc>,
) -> Result<(), AuthError> {
    if let Some(row) = throttles.find(scope, ip).await?
        && row.window_start >= window_cutoff
        && row.count >= MAX_FAILED_ATTEMPTS
    {
        return Err(rate_limited(retry_after(row.window_start)));
    }
    Ok(())
}

/// Seconds until the current throttle window rolls over (minimum 1).
fn retry_after(window_start: DateTime<Utc>) -> i64 {
    let elapsed = (Utc::now() - window_start).num_seconds().max(0);
    (THROTTLE_WINDOW_SECS - elapsed).max(1)
}

fn rate_limited(retry_after_secs: i64) -> AuthError {
    // `.max(1)` guarantees a positive value, so the unsigned cast is safe.
    let secs = u64::try_from(retry_after_secs.max(1)).unwrap_or(1);
    AuthError::RateLimited {
        retry_after_secs: secs,
    }
}
