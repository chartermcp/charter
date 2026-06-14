//! `AuthService::sign_up` — password registration business logic.
//!
//! All field problems land in one 422 JSON:API envelope (email, name, then the
//! password policy's rules). The email error is deliberately generic — it never
//! says *why* the address was rejected — so a malformed address and an
//! already-registered one are indistinguishable, and callers can't enumerate
//! accounts. The duplicate pre-check AND the unique-index race-catch both
//! funnel into the same `email_rejected()` 422.

use chrono::{DateTime, Utc};
use db::auth::{CreateAccount, CreateApiKey, CreateSession, CreateUser, SessionRow, UserRow};
use validation::rules::{email as email_rule, required_str};
use validation::{FieldError, ValidationErrors, Validator};

use crate::error::ApiError;
use crate::http::auth_inputs::SignUpRequest;
use crate::services::auth::{AuthService, password, tokens};

/// Machine `code` + human `detail` for every rejected-email response. Kept
/// generic on purpose so an invalid format, an already-registered address, and
/// the unique-index race are byte-identical (no account enumeration).
const EMAIL_REJECTED_CODE: &str = "invalid_email";
const EMAIL_REJECTED_DETAIL: &str = "must be a valid email address";

/// The single 422 email error every rejection path funnels through.
fn email_rejected() -> ApiError {
    ApiError::Validation(ValidationErrors {
        errors: vec![FieldError {
            field: "email".to_owned(),
            code: EMAIL_REJECTED_CODE,
            message: EMAIL_REJECTED_DETAIL.to_owned(),
        }],
    })
}

/// Everything the sign-up handler needs to render the 200 response + session
/// cookie. `api_key_plaintext` is shown exactly once.
pub(crate) struct SignUpOutcome {
    pub(crate) user: UserRow,
    pub(crate) session: SessionRow,
    pub(crate) token: String,
    pub(crate) expires_at: DateTime<Utc>,
    pub(crate) api_key_plaintext: String,
}

#[allow(clippy::multiple_inherent_impl)] // AuthService is intentionally split per-endpoint across files (mirrors the webhook fold).
impl AuthService {
    pub(crate) async fn sign_up(&self, body: &SignUpRequest) -> Result<SignUpOutcome, ApiError> {
        let state = &self.auth;
        if !state.config.email_password_enabled {
            return Err(ApiError::AuthForbidden);
        }
        if !state.config.password_policy.signup_enabled {
            return Err(ApiError::AuthForbidden);
        }

        let email = body.email.trim().to_lowercase();

        let mut errors = Validator::new();
        if email_rule(&email).is_err() {
            errors.push("email", EMAIL_REJECTED_CODE, EMAIL_REJECTED_DETAIL);
        }
        errors.check("name", &body.name, |n| required_str(n));
        if let Err(policy) = state
            .config
            .password_policy
            .validate(&body.password, "password")
        {
            for e in policy.errors {
                errors.push(e.field, e.code, e.message);
            }
        }
        errors.finish()?;

        let users = state.users();
        // A duplicate signup returns the exact same email error as an invalid
        // address (see `email_rejected`) so account existence can't be probed.
        if users.find_by_email(&email).await?.is_some() {
            return Err(email_rejected());
        }

        let user = match users
            .create(CreateUser {
                name: body.name.trim().to_owned(),
                email: email.clone(),
                email_verified: Some(false),
                image: None,
                role: Some(state.config.default_role.clone()),
            })
            .await
        {
            Ok(user) => user,
            // The unique-index race past the pre-check collapses into that same
            // generic email error, byte-identical to every other rejection.
            Err(db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("idx_user_email") =>
            {
                return Err(email_rejected());
            }
            Err(e) => return Err(ApiError::from(e)),
        };

        let hashed = password::hash(&body.password)?;

        state
            .accounts()
            .create(CreateAccount {
                user_id: user.id,
                account_id: user.id.to_string(),
                provider_id: "credential".to_owned(),
                password: Some(hashed),
                access_token: None,
                refresh_token: None,
                id_token: None,
                access_token_expires_at: None,
                refresh_token_expires_at: None,
                scope: None,
            })
            .await?;

        let token = tokens::random_session_token();
        // `session_ttl` is configured as a `u64` second count; the conversion
        // to `chrono::Duration` only fails for values larger than i64
        // milliseconds, which is unreachable in practice.
        #[allow(clippy::expect_used)]
        let session_ttl = chrono::Duration::from_std(state.config.session_ttl)
            .expect("session_ttl fits in chrono::Duration");
        let expires_at = Utc::now() + session_ttl;

        let session = state
            .sessions()
            .create(CreateSession {
                user_id: user.id,
                token: token.clone(),
                expires_at,
                ip_address: None,
                user_agent: None,
            })
            .await?;

        // Mint an API key alongside the session so CLI/script callers have a
        // bearer credential out of the box. Plaintext is returned in
        // `meta.apiKey` exactly once; the table stores only the hash.
        let api_key_plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let api_key_hash = tokens::hash_api_key(&api_key_plaintext);
        let api_key_start = Some(tokens::key_prefix_hint(&api_key_plaintext, 6));
        state
            .api_keys()
            .create(CreateApiKey {
                user_id: user.id,
                name: Some("Initial key".to_owned()),
                prefix: Some(tokens::DEFAULT_API_KEY_PREFIX.to_owned()),
                start: api_key_start,
                key_hash: api_key_hash,
                config_id: None,
                expires_at: None,
                permissions: None,
                metadata: None,
                rate_limit_enabled: None,
                rate_limit_max: None,
                rate_limit_time_window: None,
            })
            .await?;

        Ok(SignUpOutcome {
            user,
            session,
            token,
            expires_at,
            api_key_plaintext,
        })
    }
}
