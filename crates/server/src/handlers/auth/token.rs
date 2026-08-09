//! `POST /api/auth/token` — exchange `(email, password)` for a fresh Charter
//! API key. 200 on success; 429 + `Retry-After` when throttled.
//!
//! Failures are counted per `(scope, ip)`. After 5 in 15 minutes it returns 429
//! without hashing anything, so guessing can't also tie up the server.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use db::auth::{ApiKeyOwner, CreateApiKey};
use serde_json::{Value, json};
use validation::{Document, Valid, resource};

use crate::handlers::auth::inputs::TokenRequest;
use crate::handlers::auth::{client_ip, roles_of};
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, tokens};
use crate::state::AppState;

/// Throttle window, in seconds (15 minutes).
const THROTTLE_WINDOW_SECS: i64 = 15 * 60;
const MAX_FAILED_ATTEMPTS: i32 = 5;

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Valid(body): Valid<TokenRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "token", "auth", async {
        let ip = client_ip(&headers);
        let auth = state.auth();

        if body.email.is_empty() || body.password.is_empty() {
            return Err(AuthError::BadRequest(
                "email and password are required".to_owned(),
            ));
        }

        let email = body.email.trim().to_lowercase();
        let scope = format!("token:{email}");
        let throttles = auth.token_throttles();
        let window_cutoff = Utc::now() - chrono::Duration::seconds(THROTTLE_WINDOW_SECS);

        // Pre-check throttle so an attacker can't burn argon2 cycles trying.
        if let Some(row) = throttles.find(&scope, &ip).await?
            && row.window_start >= window_cutoff
            && row.count >= MAX_FAILED_ATTEMPTS
        {
            return Err(rate_limited(retry_after(row.window_start)));
        }

        let Some(user) = auth.users().find_by_email(&email).await? else {
            throttles.record_failure(&scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        };

        let credential = auth.accounts().find_credential(user.id).await?;
        let stored = credential.as_ref().and_then(|c| c.password.as_deref());
        let Some(stored) = stored else {
            throttles.record_failure(&scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        };

        if !password::verify(&body.password, stored)? {
            throttles.record_failure(&scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        }

        // Success: clear the counter (best-effort) and mint a fresh api-key.
        drop(throttles.clear(&scope, &ip).await);

        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

        let now = Utc::now();
        let name = Some(format!("Token - {}", now.format("%Y-%m-%d %H:%M:%S")));

        let row = auth
            .api_keys()
            .create(CreateApiKey {
                owner: ApiKeyOwner::User(user.id),
                name,
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: None,
            })
            .await?;

        let roles = roles_of(&user);
        let key_attrs = json!({
            "name": row.name,
            "tokenPrefix": row.token_prefix,
        });

        let doc: Document<Value> =
            Document::new(resource("apiKey", row.id, key_attrs)).with_meta(json!({
                "token": plaintext,
                "user": {
                    "id": user.id,
                    "email": user.email,
                    "name": user.name,
                    "emailVerified": user.email_verified,
                    "role": user.role,
                    "roles": roles,
                },
            }));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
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
