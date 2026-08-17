//! `POST /api/auth/sign-in/email` — password sign-in. Returns 200 + a
//! `Set-Cookie` session cookie; a single 401 `INVALID_CREDENTIALS` covers
//! unknown email or bad password (no enumeration).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use db::auth::CreateSession;
use serde_json::{Value, json};
use validation::{Document, resource};

use crate::handlers::auth::inputs::{JsonBody, SignInRequest};
use crate::handlers::auth::session_duration;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::{password, tokens};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    JsonBody(body): JsonBody<SignInRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "sign_in", "auth", async {
        let auth = state.auth();
        let config = auth.config();

        if !config.email_password_enabled {
            return Err(AuthError::Forbidden);
        }

        let email = body.email.trim().to_lowercase();
        let Some(user) = auth.users().find_by_email(&email).await? else {
            return Err(AuthError::InvalidCredentials);
        };

        if config.require_email_verification && !user.email_verified {
            return Err(AuthError::InvalidCredentials);
        }

        let Some(credential) = auth.accounts().find_credential(user.id).await? else {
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
            session_duration(config.session_ttl)
        };
        let expires_at = Utc::now() + ttl;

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

        let jar = cookies::set_session(jar, token.clone(), expires_at, config.cookie_secure);

        let user_id = user.id;
        let doc: Document<Value> =
            Document::new(resource("user", user_id, &user)).with_meta(json!({
                "token": token,
                "session": session,
                "redirect": false,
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

    use super::{IntoResponse, JsonBody, SignInRequest, StatusCode};

    fn request(body: &'static str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    }

    async fn body_json(response: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// `JsonBody<T>` doesn't derive `Debug`, so `Result::unwrap_err` isn't
    /// available directly.
    fn expect_rejection(
        result: Result<JsonBody<SignInRequest>, super::AuthError>,
    ) -> super::AuthError {
        match result {
            Ok(_) => panic!("expected the request to be rejected"),
            Err(err) => err,
        }
    }

    /// Mirrors the removed `sign_in_email_rejects_missing_fields` integration
    /// test: the extractor rejects before the handler ever runs.
    #[tokio::test]
    async fn rejects_missing_password_as_invalid_json() {
        let req = request(r#"{"email":"a@b.test"}"#);
        let err = expect_rejection(JsonBody::<SignInRequest>::from_request(req, &()).await);

        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = body_json(response).await;
        assert_eq!(body["errors"][0]["code"], "INVALID_JSON");
        assert!(
            body["errors"][0]["detail"]
                .as_str()
                .unwrap_or_default()
                .contains("password"),
            "detail should mention the missing field, got {body}"
        );
    }

    #[tokio::test]
    async fn valid_body_deserializes_and_passes_validation() {
        let req =
            request(r#"{"email":"alice@example.test","password":"correct-horse-battery-staple"}"#);
        let JsonBody(body) = JsonBody::<SignInRequest>::from_request(req, &())
            .await
            .expect("well-formed request should be accepted");
        assert_eq!(body.email, "alice@example.test");
        assert_eq!(body.password, "correct-horse-battery-staple");
    }
}
