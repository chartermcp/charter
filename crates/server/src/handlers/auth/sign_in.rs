//! `POST /api/auth/sign-in/email` — password sign-in. Returns 200 + a
//! `Set-Cookie` session cookie; a single 401 `INVALID_CREDENTIALS` covers
//! unknown email or bad password (no enumeration).

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use kernel::validation::{Document, resource};
use serde_json::{Value, json};
use std::net::SocketAddr;

use crate::handlers::auth::inputs::{JsonBody, SignInRequest};
use crate::http::JsonApiRespond;
use crate::services::auth::error::AuthError;
use crate::services::auth::sign_in::{PasswordSignIn, establish};
use crate::state::AppState;

pub(crate) async fn handler(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    JsonBody(body): JsonBody<SignInRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "sign_in", "auth", async {
        let established = establish(
            &state,
            jar,
            PasswordSignIn {
                headers: &headers,
                peer: Some(peer.ip()),
                email: &body.email,
                password: &body.password,
                remember_me: body.remember_me,
            },
        )
        .await?;
        let doc: Document<Value> =
            Document::new(resource("user", established.user.id, &established.user)).with_meta(
                json!({
                    "session": established.session,
                    "accessToken": established.access_token,
                    "redirect": false,
                    "url": body.callback_url,
                }),
            );

        Ok((
            StatusCode::OK,
            established.jar,
            doc.into_response_with(StatusCode::OK),
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::{Request, header};
    use axum::response::IntoResponse;
    use serde_json::Value;

    use super::{JsonBody, SignInRequest, StatusCode};
    use crate::services::auth::error::AuthError;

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

    fn expect_rejection(result: Result<JsonBody<SignInRequest>, AuthError>) -> AuthError {
        match result {
            Ok(_) => panic!("expected the request to be rejected"),
            Err(err) => err,
        }
    }

    #[tokio::test]
    async fn rejects_missing_password_as_invalid_json() {
        let req = request(r#"{"email":"a@b.test"}"#);
        let err = expect_rejection(JsonBody::<SignInRequest>::from_request(req, &()).await);

        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = body_json(response).await;
        assert_eq!(
            body["errors"][0]["code"],
            kernel::validation::codes::INVALID_JSON
        );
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
