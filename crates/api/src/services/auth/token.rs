//! `AuthService::issue_token` — exchange `(email, password)` for a fresh
//! Snaapi API key. Mirrors the Deno `registryPlugin.token` endpoint.
//!
//! Brute-force protection (H-12): every failed attempt increments a counter
//! keyed by `(scope, ip)` in `token_throttles`. After 5 failures in 15 min
//! the endpoint returns 429 + `Retry-After` without ever calling argon2 — so
//! the hash cost itself can't amplify an attack.

use std::time::Duration;

use axum::http::HeaderMap;
use chrono::Utc;
use db::auth::{ApiKeyRow, CreateApiKey, UserRow};

use crate::error::ApiError;
use crate::http::auth_inputs::TokenRequest;
use crate::services::auth::{AuthService, password, tokens};

const THROTTLE_WINDOW: Duration = Duration::from_secs(15 * 60);
const MAX_FAILED_ATTEMPTS: i32 = 5;

/// Everything the token handler needs to render the 200 response. `plaintext`
/// is shown exactly once.
pub(crate) struct TokenOutcome {
    pub(crate) row: ApiKeyRow,
    pub(crate) plaintext: String,
    pub(crate) user: UserRow,
}

#[allow(clippy::multiple_inherent_impl)] // AuthService is intentionally split per-endpoint across files (mirrors the webhook fold).
impl AuthService {
    pub(crate) async fn issue_token(
        &self,
        ip: &str,
        body: &TokenRequest,
    ) -> Result<TokenOutcome, ApiError> {
        let state = &self.auth;

        if body.email.is_empty() || body.password.is_empty() {
            return Err(ApiError::AuthBadRequest(
                "email and password are required".to_owned(),
            ));
        }

        let email = body.email.trim().to_lowercase();
        let scope = format!("token:{email}");
        let throttles = state.token_throttles();
        // `THROTTLE_WINDOW` is a 15-minute compile-time constant; conversion to
        // `chrono::Duration` cannot fail.
        #[allow(clippy::expect_used)]
        let window_cutoff = Utc::now()
            - chrono::Duration::from_std(THROTTLE_WINDOW)
                .expect("THROTTLE_WINDOW always fits in chrono::Duration");

        // 1. Pre-check throttle so an attacker can't burn argon2 cycles trying.
        if let Some(row) = throttles.find(&scope, ip).await?
            && row.window_start >= window_cutoff
            && row.count >= MAX_FAILED_ATTEMPTS
        {
            let retry_after_secs = retry_after(row.window_start, THROTTLE_WINDOW);
            return Err(rate_limited(retry_after_secs));
        }

        // 2. Look up the user + credential.
        let Some(user) = state.users().find_by_email(&email).await? else {
            throttles.record_failure(&scope, ip, window_cutoff).await?;
            return Err(ApiError::InvalidCredentials);
        };

        let credential = state.accounts().find_credential(user.id).await?;
        let stored = credential.as_ref().and_then(|c| c.password.as_deref());
        let Some(stored) = stored else {
            throttles.record_failure(&scope, ip, window_cutoff).await?;
            return Err(ApiError::InvalidCredentials);
        };

        // 3. Verify password.
        if !password::verify(&body.password, stored)? {
            throttles.record_failure(&scope, ip, window_cutoff).await?;
            return Err(ApiError::InvalidCredentials);
        }

        // 4. Success → clear the counter and mint a fresh api-key. Cleanup is
        // best-effort: a transient DB failure here shouldn't block the caller.
        drop(throttles.clear(&scope, ip).await);

        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let key_hash = tokens::hash_api_key(&plaintext);
        let start = Some(tokens::key_prefix_hint(&plaintext, 6));

        let permissions = body
            .permissions
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .filter(|s| !s.is_empty());

        let now = Utc::now();
        let name = Some(format!("Token - {}", now.format("%Y-%m-%d %H:%M:%S")));

        let row = state
            .api_keys()
            .create(CreateApiKey {
                user_id: user.id,
                name,
                prefix: Some(tokens::DEFAULT_API_KEY_PREFIX.to_owned()),
                start,
                key_hash,
                config_id: None,
                expires_at: None,
                permissions,
                metadata: None,
                rate_limit_enabled: None,
                rate_limit_max: None,
                rate_limit_time_window: None,
            })
            .await?;

        Ok(TokenOutcome {
            row,
            plaintext,
            user,
        })
    }
}

/// Best-effort client IP from headers. Trusts `x-forwarded-for` (first hop)
/// when set; falls back to `x-real-ip`; otherwise `"unknown"`. The Deno
/// implementation does the same — operators running without a trusted reverse
/// proxy should arrange to drop XFF before it reaches this service.
pub(crate) fn client_ip(headers: &HeaderMap) -> String {
    if let Some(value) = headers.get("x-forwarded-for")
        && let Ok(s) = value.to_str()
        && let Some(first) = s.split(',').next()
    {
        let trimmed = first.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Some(value) = headers.get("x-real-ip")
        && let Ok(s) = value.to_str()
    {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    "unknown".to_owned()
}

fn retry_after(window_start: chrono::DateTime<Utc>, window: Duration) -> i64 {
    let elapsed = (Utc::now() - window_start).num_seconds().max(0);
    // `window.as_secs()` is `THROTTLE_WINDOW` (15 minutes) and well below
    // `i64::MAX`; the cast can't wrap in practice.
    let window_secs = i64::try_from(window.as_secs()).unwrap_or(i64::MAX);
    (window_secs - elapsed).max(1)
}

fn rate_limited(retry_after_secs: i64) -> ApiError {
    // `retry_after_secs.max(1)` is always positive, so the unsigned cast can't
    // drop a sign bit.
    let secs = u64::try_from(retry_after_secs.max(1)).unwrap_or(1);
    ApiError::RateLimited {
        retry_after_secs: secs,
    }
}

/// Roles split helper shared by `token` + `whoami` rendering — kept here as the
/// token meta embeds the user's roles list.
pub(crate) fn roles_of(user: &UserRow) -> Vec<&str> {
    user.role
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
