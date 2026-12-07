//! Request/response DTOs for the `/api/auth/*` surface. Bodies are extracted
//! with [`crate::http::Valid`], so each request DTO implements
//! [`kernel::validation::Validate`] for static field checks; dynamic, config-driven
//! checks stay in the handlers.

use axum::Json;
use axum::extract::{FromRequest, Request};
use chrono::{DateTime, Utc};
use kernel::validation::rules::{email as email_rule, max_length, required_str};
use kernel::validation::{Validate, ValidationErrors, Validator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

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

/// Format-only email rejection. Taken addresses use
/// [`crate::services::auth::error::signup_failed`] instead so clients can tell
/// a typo from a generic sign-up failure without learning whether the address
/// is registered.
pub(crate) const INVALID_EMAIL_CODE: &str = "invalid_email";
pub(crate) const INVALID_EMAIL_DETAIL: &str = "must be a valid email address";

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
        // Malformed addresses only; duplicates are handled in the handler.
        // Password policy is config-driven and runs there too.
        let mut v = Validator::new();
        if email_rule(&self.email.trim().to_lowercase()).is_err() {
            v.push("email", INVALID_EMAIL_CODE, INVALID_EMAIL_DETAIL);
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
pub(crate) struct UpdateWhoamiRequest {
    pub(crate) name: String,
}

impl Validate for UpdateWhoamiRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name, |n| required_str(n))
            .check("name", &self.name, |n| {
                max_length(n, database::registry::rules::SHORT_TEXT_MAX)
            });
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeleteAccountRequest {
    pub(crate) current_password: String,
}

impl Validate for DeleteAccountRequest {
    // Wrong/missing credential is an undifferentiated 401 in the handler; the
    // body only needs to deserialize.
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenRequest {
    pub(crate) email: String,
    pub(crate) password: String,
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
}

impl Validate for CreateApiKeyRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

/// Wire projection of an `api_keys` row. Never carries `token_hash`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApiKeySummary {
    pub(crate) id: Uuid,
    pub(crate) name: Option<String>,
    /// Leading characters of the plaintext, so a key is recognizable in a
    /// listing without exposing anything usable.
    pub(crate) token_prefix: String,
    pub(crate) user_id: Uuid,
    pub(crate) enabled: bool,
    pub(crate) expires_at: Option<DateTime<Utc>>,
    pub(crate) last_request: Option<DateTime<Utc>>,
    pub(crate) request_count: i64,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
}

impl From<database::db::auth::ApiKeyRow> for ApiKeySummary {
    fn from(row: database::db::auth::ApiKeyRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            token_prefix: row.token_prefix,
            user_id: row.user_id,
            enabled: row.enabled,
            expires_at: row.expires_at,
            last_request: row.last_request,
            request_count: row.request_count,
            created_at: row.created_at,
            updated_at: row.updated_at,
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
    use super::{INVALID_EMAIL_CODE, SignUpRequest};
    use kernel::testing::TestResponse;
    use kernel::validation::Validate;

    fn req(name: &str, email: &str, password: &str) -> SignUpRequest {
        SignUpRequest {
            name: name.to_owned(),
            email: email.to_owned(),
            password: password.to_owned(),
            callback_url: None,
        }
    }

    /// Every malformed-email shape uses `invalid_email` (format only).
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

        for (_case, email) in cases {
            let err = req("Alice", email, "long-enough-pw").validate().unwrap_err();
            TestResponse::from_validation(&err)
                .assert_unprocessable()
                .assert_json_count_at("errors", 1)
                .assert_invalid(&["email"])
                .assert_valid(&["name", "password"])
                .assert_error_code(INVALID_EMAIL_CODE)
                .assert_invalid_messages(&[("email", INVALID_EMAIL_CODE)]);
        }
    }

    #[test]
    fn rejects_blank_name() {
        let err = req("", "alice@example.test", "long-enough-pw").validate().unwrap_err();
        TestResponse::from_validation(&err)
            .assert_unprocessable()
            .assert_json_count_at("errors", 1)
            .assert_invalid(&["name"])
            .assert_valid(&["email"])
            .assert_error_code("required");
    }

    #[test]
    fn rejects_whitespace_only_name() {
        let err = req("   ", "alice@example.test", "long-enough-pw")
            .validate()
            .unwrap_err();
        TestResponse::from_validation(&err)
            .assert_unprocessable()
            .assert_invalid(&["name"])
            .assert_invalid_messages(&[("name", "required")]);
    }

    #[test]
    fn accepts_well_formed_request() {
        assert!(req("Alice", "alice@example.test", "long-enough-pw").validate().is_ok());
    }

    #[test]
    fn update_whoami_rejects_blank_name() {
        use super::UpdateWhoamiRequest;

        let err = UpdateWhoamiRequest { name: "   ".to_owned() }.validate().unwrap_err();
        TestResponse::from_validation(&err)
            .assert_unprocessable()
            .assert_invalid(&["name"])
            .assert_invalid_messages(&[("name", "required")]);
    }

    #[test]
    fn update_whoami_accepts_a_name() {
        use super::UpdateWhoamiRequest;

        assert!(
            UpdateWhoamiRequest {
                name: "Augusta".to_owned(),
            }
            .validate()
            .is_ok()
        );
    }
}
