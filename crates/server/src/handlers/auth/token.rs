//! `POST /api/auth/token` — exchange `(email, password)` for a fresh Charter
//! API key. 200 on success; 429 + `Retry-After` when throttled.
//!
//! Failures are counted per `(scope, ip)`. After 5 in 15 minutes it returns 429
//! without hashing anything, so guessing can't also tie up the server.

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use chrono::Utc;
use kernel::db::auth::CreateApiKey;
use kernel::validation::{Document, resource};
use serde_json::{Value, json};
use std::net::SocketAddr;

use crate::handlers::auth::inputs::TokenRequest;
use crate::handlers::auth::{client_ip, roles_of};
use crate::http::{JsonApiRespond, Valid};
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, throttle, tokens};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Valid(body): Valid<TokenRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "token", "auth", async {
        let auth = state.auth();
        let ip = client_ip(&headers, Some(peer.ip()), &auth.config().trusted_proxies);

        if body.email.is_empty() || body.password.is_empty() {
            return Err(AuthError::BadRequest(
                "email and password are required".to_owned(),
            ));
        }

        let email = body.email.trim().to_lowercase();
        let scope = format!("token:{email}");
        let throttles = auth.token_throttles();
        let window_cutoff = throttle::window_cutoff(Utc::now());

        // Pre-check throttle so an attacker can't burn argon2 cycles trying.
        throttle::check_and_throttle_both(&throttles, &scope, &ip, window_cutoff).await?;

        let Some(user) = auth.users().find_by_email(&email).await? else {
            throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
            password::verify_dummy(&body.password);
            return Err(AuthError::InvalidCredentials);
        };

        let credential = auth.accounts().find_credential(user.id).await?;
        let stored = credential.as_ref().and_then(|c| c.password.as_deref());
        let Some(stored) = stored else {
            throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
            password::verify_dummy(&body.password);
            return Err(AuthError::InvalidCredentials);
        };

        if !password::verify(&body.password, stored)? {
            throttle::record_failure_both(&throttles, &scope, &ip, window_cutoff).await?;
            return Err(AuthError::InvalidCredentials);
        }

        // Success: clear both counters (best-effort) and mint a fresh api-key.
        throttle::clear_both(&throttles, &scope, &ip).await;

        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

        let now = Utc::now();
        let name = Some(format!("Token - {}", now.format("%Y-%m-%d %H:%M:%S")));

        let row = auth
            .api_keys()
            .create(CreateApiKey {
                user_id: user.id,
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

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::{Request, StatusCode};
    use axum::response::IntoResponse;
    use serde_json::Value;

    use super::TokenRequest;
    use crate::handlers::auth::inputs::JsonBody;

    fn json_request(body: &'static str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .expect("build request")
    }

    /// A missing field fails to deserialize into `TokenRequest`, so this never
    /// reaches the handler's own empty-string check — it's rejected by the
    /// extractor as malformed JSON.
    #[tokio::test]
    async fn rejects_missing_password_field_as_invalid_json() {
        let req = json_request(r#"{"email":"x@y.test"}"#);

        let Err(rejection) = JsonBody::<TokenRequest>::from_request(req, &()).await else {
            panic!("missing password should fail to parse");
        };
        let response = rejection.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        let body: Value = serde_json::from_slice(&bytes).expect("json body");
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some(kernel::validation::codes::INVALID_JSON)
        );
    }

    #[tokio::test]
    async fn parses_a_well_formed_request() {
        let req = json_request(r#"{"email":"x@y.test","password":"pw"}"#);

        let Ok(JsonBody(parsed)) = JsonBody::<TokenRequest>::from_request(req, &()).await else {
            panic!("well-formed body should parse");
        };
        assert_eq!(parsed.email, "x@y.test");
        assert_eq!(parsed.password, "pw");
    }
}
