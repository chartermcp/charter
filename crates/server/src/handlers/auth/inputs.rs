//! Request/response DTOs for the `/api/auth/*` surface.
//!
//! Ported from `crates/api/src/http/auth_inputs.rs`. The bodies are extracted
//! with [`validation::Valid`], so each request DTO implements
//! [`validation::Validate`]. Only the *static* field checks live here (via
//! [`validation::rules`]); dynamic, config-driven checks (the password policy,
//! the sign-up toggle, throttle/dedup) stay in the handlers.

use axum::Json;
use axum::extract::{FromRequest, Request};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
use validation::rules::{email as email_rule, required_str};
use validation::{Validate, ValidationErrors, Validator};

use crate::services::auth::error::AuthError;

/// Body extractor for the `/api/auth/*` handlers that must match the `api`
/// crate's `JsonBody` wire contract: any JSON parse/shape failure (malformed,
/// empty, missing or wrong-typed field) is reported as `400 INVALID_JSON` on
/// the auth plane — uppercase code, JSON:API envelope — rather than axum's
/// default text/plain `422` (or the `Valid` extractor's lowercase 422). After a
/// successful decode it still runs [`Validate::validate`], so static field
/// rules (e.g. the generic `invalid_email`) surface through the shared 422
/// validation envelope exactly as before.
pub(crate) struct JsonBody<T>(pub(crate) T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
{
    type Rejection = AuthError;

    async fn from_request(req: Request, state: &S) -> Result<Self, AuthError> {
        let Json(value) = Json::<T>::from_request(req, state)
            .await
            .map_err(|rejection| AuthError::InvalidJson(rejection.body_text()))?;
        value.validate()?;
        Ok(Self(value))
    }
}

/// Machine `code` + human `detail` for every rejected-email response. Kept
/// generic on purpose so an invalid format, an already-registered address, and
/// the unique-index race are byte-identical (no account enumeration).
pub(crate) const EMAIL_REJECTED_CODE: &str = "invalid_email";
pub(crate) const EMAIL_REJECTED_DETAIL: &str = "must be a valid email address";

#[derive(Debug, Deserialize)]
pub(crate) struct SignUpRequest {
    pub(crate) name: String,
    pub(crate) email: String,
    pub(crate) password: String,
    // Accepted for wire-format parity with Better Auth; echoed back in the
    // response as `url` so the client can drive a post-signup redirect.
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

impl Validate for SignUpRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        // The email error is deliberately generic — it never says *why* the
        // address was rejected, so a malformed address and (in the handler) an
        // already-registered one are indistinguishable. The password policy is
        // config-driven, so it runs in the handler, not here.
        let mut v = Validator::new();
        if email_rule(&self.email.trim().to_lowercase()).is_err() {
            v.push("email", EMAIL_REJECTED_CODE, EMAIL_REJECTED_DETAIL);
        }
        v.check("name", &self.name, |n| required_str(n));
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct SignInRequest {
    pub(crate) email: String,
    pub(crate) password: String,
    /// When `Some(false)` we issue a transient (24h) session cookie instead of
    /// the configured `session_ttl`; defaults to remembered.
    #[serde(default, rename = "rememberMe")]
    pub(crate) remember_me: Option<bool>,
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

impl Validate for SignInRequest {
    // Sign-in returns a single undifferentiated 401 for any credential problem
    // (no enumeration), so there is no per-field validation to surface here.
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangePasswordRequest {
    pub(crate) current_password: String,
    pub(crate) new_password: String,
    #[serde(default)]
    pub(crate) revoke_other_sessions: Option<bool>,
}

impl Validate for ChangePasswordRequest {
    // The new password is checked against the config-driven policy in the
    // handler; nothing static to validate here.
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenRequest {
    pub(crate) email: String,
    pub(crate) password: String,
    /// Optional scoped permissions, applied verbatim to the new api-key row's
    /// `permissions` column.
    #[serde(default)]
    pub(crate) permissions: Option<Value>,
}

impl Validate for TokenRequest {
    // The handler returns `400 BAD_REQUEST` for missing email/password to match
    // the `api` wire contract, so this stays a no-op.
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateApiKeyRequest {
    /// Optional human label.
    #[serde(default)]
    pub(crate) name: Option<String>,
    /// Optional absolute expiry. If omitted the key never expires.
    #[serde(default)]
    pub(crate) expires_at: Option<DateTime<Utc>>,
    /// Optional JSON `KeyPermissions` blob, stored as a text column.
    #[serde(default)]
    pub(crate) permissions: Option<Value>,
}

impl Validate for CreateApiKeyRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApiKeySummary {
    pub(crate) id: Uuid,
    pub(crate) name: Option<String>,
    pub(crate) prefix: Option<String>,
    pub(crate) start: Option<String>,
    pub(crate) user_id: Uuid,
    pub(crate) enabled: Option<bool>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
    pub(crate) last_request: Option<DateTime<Utc>>,
    pub(crate) request_count: i64,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
    /// Decoded JSON if `apikey.permissions` parsed successfully.
    pub(crate) permissions: Option<Value>,
}

impl From<db::auth::ApiKeyRow> for ApiKeySummary {
    fn from(row: db::auth::ApiKeyRow) -> Self {
        let permissions = row
            .permissions
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        Self {
            id: row.id,
            name: row.name,
            prefix: row.prefix,
            start: row.start,
            user_id: row.reference_id,
            enabled: row.enabled,
            expires_at: row.expires_at,
            last_request: row.last_request,
            request_count: row.request_count,
            created_at: row.created_at,
            updated_at: row.updated_at,
            permissions,
        }
    }
}

/// Query parameters for `GET /api/auth/oauth/{provider}/authorize`.
#[derive(Debug, Deserialize)]
pub(crate) struct AuthorizeQuery {
    /// Where to land the user after a successful login. Validated against the
    /// configured trusted-origin allow-list to prevent open redirects (US-022).
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}
