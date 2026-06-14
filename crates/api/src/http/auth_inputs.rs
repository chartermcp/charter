//! Request/response DTOs for the `/api/auth/*` surface, plus the `JsonBody<T>`
//! extractor (folded in from the former `auth` crate). Keeping these here lets
//! the thin handlers and the `AuthService` share one definition.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::ApiError;

/// Drop-in replacement for `axum::Json<T>` with JSON-shaped rejections.
///
/// Rejections round-trip through [`ApiError::InvalidJson`] — i.e. a malformed
/// body returns `400 INVALID_JSON` with a JSON envelope instead of axum's
/// default `422 text/plain "Failed to deserialize the JSON body..."`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct JsonBody<T>(pub(crate) T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(ApiError::InvalidJson(rejection_message(&rejection))),
        }
    }
}

/// Pull a human-readable message off a `JsonRejection`.
fn rejection_message(rejection: &JsonRejection) -> String {
    rejection.body_text()
}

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

#[derive(Debug, Deserialize)]
pub(crate) struct SignInRequest {
    pub(crate) email: String,
    pub(crate) password: String,
    /// When `Some(false)` we issue a transient (24h) session cookie instead of
    /// the configured `session_ttl`; defaults to remembered. Matches Better
    /// Auth's behavior where `rememberMe: false` produces a session cookie
    /// (`Max-Age` unset) — we approximate by shortening the row + cookie TTL.
    #[serde(default, rename = "rememberMe")]
    pub(crate) remember_me: Option<bool>,
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangePasswordRequest {
    pub(crate) current_password: String,
    pub(crate) new_password: String,
    #[serde(default)]
    pub(crate) revoke_other_sessions: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenRequest {
    pub(crate) email: String,
    pub(crate) password: String,
    /// Optional scoped permissions, applied verbatim to the new api-key row's
    /// `permissions` column. The resource-authorization layer (Phase 4)
    /// validates these against the caller's role; this endpoint accepts any
    /// JSON shape.
    #[serde(default)]
    pub(crate) permissions: Option<Value>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateApiKeyRequest {
    /// Optional human label. Better Auth caps this at 32 chars by default.
    #[serde(default)]
    pub(crate) name: Option<String>,
    /// Optional absolute expiry. If omitted the key never expires.
    #[serde(default)]
    pub(crate) expires_at: Option<DateTime<Utc>>,
    /// Optional JSON `KeyPermissions` blob, stored as a text column. The
    /// resource-authorization middleware (Phase 4) intersects this with the
    /// caller's role bounds; this endpoint accepts it verbatim.
    #[serde(default)]
    pub(crate) permissions: Option<Value>,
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

#[derive(Debug, Deserialize)]
pub(crate) struct AuthorizeQuery {
    /// Where to land the user after a successful login. Validated against the
    /// configured trusted-origin allow-list to prevent open redirects (US-022).
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}
