//! `POST /api/auth/sign-up/email` — password registration. Returns 200 + a
//! `Set-Cookie` session cookie and a one-time `meta.apiKey`. The email error is
//! deliberately generic (see [`inputs::EMAIL_REJECTED_CODE`]) so callers can't
//! enumerate accounts.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use db::auth::{CreateAccount, CreateApiKey, CreateSession, CreateUser};
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::handlers::auth::inputs::{JsonBody, SignUpRequest};
use crate::handlers::auth::session_duration;
use crate::services::auth::cookies;
use crate::services::auth::error::{AuthError, email_rejected};
use crate::services::auth::{password, tokens};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<SignUpRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "sign_up", "auth", async {
        let auth = state.auth();
        let config = auth.config();

        if !config.email_password_enabled || !config.password_policy.signup_enabled {
            return Err(AuthError::Forbidden);
        }

        // Static email/name checks ran in `SignUpRequest::validate`; policy is config-driven.
        config
            .password_policy
            .validate(&body.password, "password")?;

        let email = body.email.trim().to_lowercase();

        let users = auth.users();
        // Duplicate signup returns the same email error as invalid (see `email_rejected`).
        if users.find_by_email(&email).await?.is_some() {
            return Err(email_rejected());
        }

        let user = match users
            .create(CreateUser {
                name: body.name.trim().to_owned(),
                email: email.clone(),
                email_verified: Some(false),
                image: None,
                role: Some(config.default_role.clone()),
            })
            .await
        {
            Ok(user) => user,
            // The unique-index race past the pre-check collapses into the same generic error.
            Err(db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("idx_user_email") =>
            {
                return Err(email_rejected());
            }
            Err(e) => return Err(AuthError::from(e)),
        };

        let hashed = password::hash(&body.password)?;

        auth.accounts()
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
        let expires_at = Utc::now() + session_duration(config.session_ttl);

        let session = auth
            .sessions()
            .create(CreateSession {
                user_id: user.id,
                token: token.clone(),
                expires_at,
                ip_address: None,
                user_agent: None,
            })
            .await?;

        // Mint an API key too so CLI/script callers have a bearer credential; plaintext
        // is returned in `meta.apiKey` exactly once, the table stores only the hash.
        let api_key_plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let api_key_hash = tokens::hash_api_key(&api_key_plaintext);
        let api_key_start = Some(tokens::key_prefix_hint(&api_key_plaintext, 6));
        auth.api_keys()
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

        let jar = cookies::set_session(jar, token.clone(), expires_at, config.cookie_secure);

        let user_id = user.id;
        let doc: Document<Value> =
            Document::new(resource("user", user_id, &user)).with_meta(json!({
                "token": token,
                "apiKey": api_key_plaintext,
                "session": session,
                "url": body.callback_url,
            }));

        Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
    })
    .await
}
