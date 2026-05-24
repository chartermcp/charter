//! POST /api/auth/sign-up/email
//!
//! Body: `{ name, email, password, callbackURL? }`
//!
//! Response 200 (JSON:API):
//! ```json
//! {
//!   "data": { "type": "user", "id": "<uuid>", "attributes": { ... } },
//!   "meta": { "token": "...", "session": { ... }, "url": null }
//! }
//! ```
//! Carries a `Set-Cookie` header for the signed session cookie.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use db::auth::{CreateAccount, CreateSession, CreateUser};
use serde::Deserialize;
use serde_json::{Value, json};
use validation::rules::email as email_rule;
use validation::{Document, resource};

use crate::cookies;
use crate::error::{AuthError, AuthResult};
use crate::extract::JsonBody;
use crate::password;
use crate::state::AuthState;
use crate::tokens;

#[derive(Debug, Deserialize)]
pub(crate) struct SignUpRequest {
    pub name: String,
    pub email: String,
    pub password: String,
    // Accepted for wire-format parity with Better Auth; echoed back in the
    // response as `url` so the client can drive a post-signup redirect.
    #[serde(default, rename = "callbackURL")]
    pub callback_url: Option<String>,
}

pub(crate) async fn handler(
    State(state): State<AuthState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<SignUpRequest>,
) -> AuthResult<impl IntoResponse> {
    if !state.config.email_password_enabled {
        return Err(AuthError::Forbidden);
    }

    let email = body.email.trim().to_lowercase();
    if email_rule(&email).is_err() {
        return Err(AuthError::BadRequest("email"));
    }
    if body.name.trim().is_empty() {
        return Err(AuthError::BadRequest("name"));
    }
    if body.password.len() < 8 {
        return Err(AuthError::BadRequest("password"));
    }

    let users = state.users();
    // Don't differentiate "email already registered" from "email rejected" —
    // a distinct response here would let an unauthenticated caller enumerate
    // which addresses already have accounts.
    if users.find_by_email(&email).await?.is_some() {
        return Err(AuthError::BadRequest("email"));
    }

    let user = users
        .create(CreateUser {
            name: body.name.trim().to_owned(),
            email: email.clone(),
            email_verified: Some(false),
            image: None,
            role: Some(state.config.default_role.clone()),
        })
        .await?;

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
    // `session_ttl` is configured as a `u64` second count; the conversion to
    // `chrono::Duration` only fails for values larger than i64 milliseconds,
    // which is unreachable in practice.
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

    let jar = cookies::set_session(jar, token.clone(), expires_at, state.config.cookie_secure);

    let user_id = user.id;
    let doc: Document<Value> = Document::new(resource("user", user_id, &user)).with_meta(json!({
        "token": token,
        "session": session,
        "url": body.callback_url,
    }));

    Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
}
