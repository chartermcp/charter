//! POST /api/auth/sign-in/email
//!
//! Body: `{ email, password, rememberMe?, callbackURL? }`
//!
//! Response 200 (JSON:API):
//! ```json
//! {
//!   "data": { "type": "user", "id": "<uuid>", "attributes": { ... } },
//!   "meta": { "token": "...", "session": { ... }, "redirect": false, "url": null }
//! }
//! ```
//! 401 `INVALID_CREDENTIALS` for unknown email OR bad password (no enumeration).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use db::auth::CreateSession;
use serde::Deserialize;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::cookies;
use crate::error::{AuthError, AuthResult};
use crate::extract::JsonBody;
use crate::password;
use crate::state::AuthState;
use crate::tokens;

#[derive(Debug, Deserialize)]
pub(crate) struct SignInRequest {
    pub email: String,
    pub password: String,
    /// When `Some(false)` we issue a transient (24h) session cookie instead of
    /// the configured `session_ttl`; defaults to remembered. Matches Better
    /// Auth's behavior where `rememberMe: false` produces a session cookie
    /// (`Max-Age` unset) — we approximate by shortening the row + cookie TTL.
    #[serde(default, rename = "rememberMe")]
    pub remember_me: Option<bool>,
    #[serde(default, rename = "callbackURL")]
    pub callback_url: Option<String>,
}

pub(crate) async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<SignInRequest>,
) -> AuthResult<impl IntoResponse> {
    if !state.config.email_password_enabled {
        return Err(AuthError::Forbidden);
    }

    let email = body.email.trim().to_lowercase();
    let user = state.users().find_by_email(&email).await?;

    let Some(user) = user else {
        return Err(AuthError::InvalidCredentials);
    };

    if state.config.require_email_verification && !user.email_verified {
        return Err(AuthError::InvalidCredentials);
    }

    let credential = state.accounts().find_credential(user.id).await?;
    let Some(credential) = credential else {
        return Err(AuthError::InvalidCredentials);
    };
    let Some(stored_hash) = credential.password.as_deref() else {
        return Err(AuthError::InvalidCredentials);
    };

    if !password::verify(&body.password, stored_hash)? {
        return Err(AuthError::InvalidCredentials);
    }

    let token = tokens::random_session_token();
    let ttl = if matches!(body.remember_me, Some(false)) {
        chrono::Duration::hours(24)
    } else {
        // session_ttl is sourced from `SESSION_TTL_SECONDS` (u64 seconds); the
        // `chrono::Duration` conversion only fails for values exceeding i64
        // milliseconds — astronomically large and not reachable from config.
        #[allow(clippy::expect_used)]
        chrono::Duration::from_std(state.config.session_ttl)
            .expect("session_ttl fits in chrono::Duration")
    };
    let expires_at = Utc::now() + ttl;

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

    let jar = cookies::set_session(jar, token.clone(), expires_at, state.config.cookie_secure);

    let user_id = user.id;
    let doc: Document<Value> = Document::new(resource("user", user_id, &user)).with_meta(json!({
        "token": token,
        "session": session,
        "redirect": false,
        "url": body.callback_url,
    }));

    Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
}
