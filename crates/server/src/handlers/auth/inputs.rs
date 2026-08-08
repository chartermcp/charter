//! Request/response DTOs for the `/api/auth/*` surface. Bodies are extracted
//! with [`validation::Valid`], so each request DTO implements
//! [`validation::Validate`] for static field checks; dynamic, config-driven
//! checks stay in the handlers.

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

/// Body extractor matching the `api` crate's `JsonBody` wire contract: any
/// parse/shape failure reports `400 INVALID_JSON` (JSON:API envelope) instead
/// of axum's default `422`. A successful decode still runs [`Validate::validate`].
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

/// Machine `code` + human `detail` for every rejected-email response, kept
/// generic so an invalid, duplicate, or racing address are indistinguishable.
pub(crate) const EMAIL_REJECTED_CODE: &str = "invalid_email";
pub(crate) const EMAIL_REJECTED_DETAIL: &str = "must be a valid email address";

#[derive(Debug, Deserialize)]
pub(crate) struct SignUpRequest {
    pub(crate) name: String,
    pub(crate) email: String,
    pub(crate) password: String,
    // Wire-format parity with Better Auth; echoed back as `url` for a post-signup redirect.
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

impl Validate for SignUpRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        // Email error stays generic (see `EMAIL_REJECTED_CODE`); password policy is
        // config-driven and runs in the handler, not here.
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
    /// `Some(false)` issues a transient (24h) cookie instead of `session_ttl`.
    #[serde(default, rename = "rememberMe")]
    pub(crate) remember_me: Option<bool>,
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

impl Validate for SignInRequest {
    // Sign-in returns one undifferentiated 401 for any credential problem (no enumeration).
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
    // New password is checked against the config-driven policy in the handler.
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenRequest {
    pub(crate) email: String,
    pub(crate) password: String,
    /// Optional scoped permissions, applied verbatim to the new api-key row.
    #[serde(default)]
    pub(crate) permissions: Option<Value>,
}

impl Validate for TokenRequest {
    // Handler returns `400 BAD_REQUEST` for missing email/password; no-op here.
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
    /// Post-login redirect target; validated against the trusted-origin
    /// allow-list to prevent open redirects.
    #[serde(default, rename = "callbackURL")]
    pub(crate) callback_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{EMAIL_REJECTED_CODE, SignUpRequest};
    use validation::Validate;

    fn req(name: &str, email: &str, password: &str) -> SignUpRequest {
        SignUpRequest {
            name: name.to_owned(),
            email: email.to_owned(),
            password: password.to_owned(),
            callback_url: None,
        }
    }

    /// Every malformed-email shape collapses onto the same generic
    /// `invalid_email` code (see [`EMAIL_REJECTED_CODE`]).
    #[test]
    fn rejects_every_malformed_email_shape() {
        let cases = [
            ("missing @", "not-an-email"),
            ("missing domain after @", "jason@"),
            ("missing local part", "@example.com"),
            ("domain has no TLD", "alice@example"),
            ("contains internal whitespace", "alice @example.com"),
            ("empty string", ""),
            ("only whitespace", "   "),
        ];

        for (case, email) in cases {
            let err = req("Alice", email, "long-enough-pw")
                .validate()
                .unwrap_err();
            assert_eq!(
                err.errors.len(),
                1,
                "case {case:?}: expected exactly one error"
            );
            assert_eq!(err.errors[0].field, "email", "case {case:?}");
            assert_eq!(err.errors[0].code, EMAIL_REJECTED_CODE, "case {case:?}");
        }
    }

    #[test]
    fn rejects_blank_name() {
        let err = req("", "alice@example.test", "long-enough-pw")
            .validate()
            .unwrap_err();
        assert_eq!(err.errors.len(), 1);
        assert_eq!(err.errors[0].field, "name");
        assert_eq!(err.errors[0].code, "required");
    }

    #[test]
    fn rejects_whitespace_only_name() {
        let err = req("   ", "alice@example.test", "long-enough-pw")
            .validate()
            .unwrap_err();
        assert_eq!(err.errors.len(), 1);
        assert_eq!(err.errors[0].field, "name");
        assert_eq!(err.errors[0].code, "required");
    }

    #[test]
    fn accepts_well_formed_request() {
        assert!(
            req("Alice", "alice@example.test", "long-enough-pw")
                .validate()
                .is_ok()
        );
    }
}
