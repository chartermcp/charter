//! `POST /api/auth/sign-up/email` — password registration. Returns 200 + a
//! `Set-Cookie` session cookie and a one-time `meta.apiKey`.
//!
//! A taken (or racing) address returns 422
//! [`signup_failed`](crate::services::auth::error::signup_failed) — not
//! `invalid_email` — so format failures stay truthful while account existence
//! stays hidden. Sign-up uses a per-IP attempt budget (every success or
//! failure, any email) plus per-email failure buckets; duplicates pay a dummy
//! hash for timing parity. A later Pro/SMTP path may replace this with a
//! uniform “check your inbox” response; that is not implemented here.

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use database::db::auth::{CreateAccount, CreateApiKey, CreateSession, CreateUser};
use kernel::validation::{Document, resource};
use serde_json::{Value, json};
use std::net::SocketAddr;

use crate::handlers::auth::client_ip;
use crate::handlers::auth::inputs::{JsonBody, SignUpRequest};
use crate::handlers::auth::session_duration;
use crate::http::JsonApiRespond;
use crate::services::auth::cookies;
use crate::services::auth::error::{AuthError, signup_failed};
use crate::services::auth::{password, throttle, tokens};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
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
        config.password_policy.validate(&body.password, "password")?;

        let email = body.email.trim().to_lowercase();
        let email_scope = format!("sign-up:{email}");
        let throttles = auth.token_throttles();
        let window_cutoff = throttle::window_cutoff(Utc::now());
        let ip = client_ip(&headers, Some(peer.ip()), &config.trusted_proxies);

        // Reserve the per-IP attempt (any email) before lookup / argon2 / create
        // so concurrent probes cannot exceed the cap, and a throttle write cannot
        // fail after the account already exists. Same 429 for taken or new.
        throttle::reserve_signup_ip_attempt(&throttles, &ip, window_cutoff).await?;
        // Per-email failure buckets (same shape as sign-in/token).
        throttle::check_and_throttle_both(&throttles, &email_scope, &ip, window_cutoff).await?;

        let users = auth.users();
        // Taken address: generic signup_failed (not invalid_email) + dummy work.
        if users.find_by_email(&email).await?.is_some() {
            throttle::record_failure_both(&throttles, &email_scope, &ip, window_cutoff).await?;
            password::verify_dummy(&body.password);
            return Err(signup_failed());
        }

        let user = match users
            .create(CreateUser {
                name: body.name.trim().to_owned(),
                email,
                email_verified: Some(false),
                image: None,
                role: Some(config.default_role.clone()),
            })
            .await
        {
            Ok(user) => user,
            // Unique-index race past the pre-check: same opaque failure + timing.
            Err(database::db::Error::UniqueViolation { constraint, .. })
                if constraint.as_deref() == Some("metadata_idx_users_email") =>
            {
                throttle::record_failure_both(&throttles, &email_scope, &ip, window_cutoff).await?;
                password::verify_dummy(&body.password);
                return Err(signup_failed());
            }
            Err(e) => return Err(AuthError::from(e)),
        };

        database::ledger::Activity::new(
            state.ledger(),
            database::ledger::Entity {
                kind: "user".to_owned(),
                id: user.id.to_string(),
                label: Some(user.email.clone()),
            },
            "http",
        )
        .record(
            "user.created",
            database::ledger::Entity {
                kind: "user".to_owned(),
                id: user.id.to_string(),
                label: Some(user.email.clone()),
            },
            json!({
                "after": {
                    "id": user.id,
                    "email": user.email,
                    "name": user.name,
                    "role": user.role,
                }
            }),
        )
        .await;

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

        // Per-IP attempt was reserved up front; clear only the per-email failure
        // buckets (best-effort) before minting a session.
        throttle::clear_both(&throttles, &email_scope, &ip).await;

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
        auth.api_keys()
            .create(CreateApiKey {
                user_id: user.id,
                name: Some("Initial key".to_owned()),
                token_prefix: tokens::key_prefix_hint(&api_key_plaintext, 6),
                token_hash: tokens::hash_api_key(&api_key_plaintext),
                expires_at: None,
            })
            .await?;

        let jar = cookies::set_session(jar, token, expires_at, config.cookie_secure);
        let (access_token, access_expires) =
            crate::services::auth::access_token::mint_session_access(auth, &user, &session)?;
        let jar = cookies::set_access(jar, access_token.clone(), access_expires, config.cookie_secure);

        let user_id = user.id;
        let doc: Document<Value> = Document::new(resource("user", user_id, &user)).with_meta(json!({
            "apiKey": api_key_plaintext,
            "session": session,
            "accessToken": access_token,
            "url": body.callback_url,
        }));

        Ok((StatusCode::OK, jar, doc.into_response_with(StatusCode::OK)))
    })
    .await
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::{Request, header};
    use serde_json::Value;

    use super::{IntoResponse, JsonBody, SignUpRequest, StatusCode};
    use crate::services::auth::error::{SIGNUP_FAILED_CODE, SIGNUP_FAILED_DETAIL, signup_failed};

    fn request(body: &'static str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    }

    async fn body_json(response: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// `JsonBody<T>` doesn't derive `Debug`, so `Result::unwrap_err` isn't
    /// available directly.
    fn expect_rejection(result: Result<JsonBody<SignUpRequest>, super::AuthError>) -> super::AuthError {
        match result {
            Ok(_) => panic!("expected the request to be rejected"),
            Err(err) => err,
        }
    }

    /// Mirrors the removed `sign_up_email_rejects_missing_fields` integration
    /// test: the extractor rejects before the handler ever runs.
    #[tokio::test]
    async fn rejects_missing_password_as_invalid_json() {
        let req = request(r#"{"name":"Alice","email":"alice@example.test"}"#);
        let err = expect_rejection(JsonBody::<SignUpRequest>::from_request(req, &()).await);

        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = body_json(response).await;
        assert_eq!(body["errors"][0]["code"], kernel::validation::codes::INVALID_JSON);
        assert!(
            body["errors"][0]["detail"]
                .as_str()
                .unwrap_or_default()
                .contains("password"),
            "detail should mention the missing field, got {body}"
        );
    }

    /// Mirrors the removed `sign_up_email_rejects_empty_body` integration test.
    #[tokio::test]
    async fn rejects_empty_body_as_invalid_json() {
        let req = request("");
        let err = expect_rejection(JsonBody::<SignUpRequest>::from_request(req, &()).await);

        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = body_json(response).await;
        assert_eq!(body["errors"][0]["code"], kernel::validation::codes::INVALID_JSON);
    }

    #[tokio::test]
    async fn taken_email_renders_signup_failed_not_invalid_email() {
        let response = signup_failed().into_response();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(response).await;
        assert_eq!(body["errors"][0]["code"], SIGNUP_FAILED_CODE);
        assert_eq!(body["errors"][0]["detail"], SIGNUP_FAILED_DETAIL);
        assert_eq!(body["errors"][0]["source"]["pointer"], "/email");
        let detail = body["errors"][0]["detail"].as_str().unwrap_or_default();
        assert!(
            !detail.to_ascii_lowercase().contains("invalid"),
            "detail must not claim an invalid email: {detail}"
        );
        assert!(
            !detail.to_ascii_lowercase().contains("already")
                && !detail.to_ascii_lowercase().contains("exists")
                && !detail.to_ascii_lowercase().contains("registered"),
            "detail must not claim the account exists: {detail}"
        );
    }
}
