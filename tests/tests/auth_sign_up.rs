//! Integration test: POST /api/auth/sign-up/email — full outside-in flow.
//!
//! Exercises HTTP request → handler → Postgres write → cookie response. Copy
//! this as a template for new tests. Responses follow the JSON:API spec:
//! - success: `{ "data": { "type", "id", "attributes": {...} }, "meta": {...} }`
//! - error:   `{ "errors": [{ "status", "code", "title", "detail", "source"? }] }`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

const JSONAPI_CT: &str = "application/vnd.api+json";

fn assert_jsonapi_content_type(response: &reqwest::Response) {
    let ct = response
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    assert!(
        ct.starts_with(JSONAPI_CT),
        "expected Content-Type {JSONAPI_CT}, got {ct:?}"
    );
}

#[tokio::test]
async fn sign_up_email_creates_user_and_sets_session_cookie() {
    // Arrange
    let app = TestApp::spawn().await;
    let email = format!("alice-{}@example.test", Uuid::new_v4());

    // Act
    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice Example",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .expect("request completes");

    // Assert
    assert_eq!(response.status(), 200, "expected 200 OK");

    let has_session_cookie = response
        .cookies()
        .any(|c| c.name() == "snaapi_auth_session_token");
    assert!(
        has_session_cookie,
        "Set-Cookie should include snaapi_auth_session_token"
    );

    assert_jsonapi_content_type(&response);

    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], json!("user"), "primary resource type");
    assert_eq!(
        body["data"]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );
    assert!(
        body["meta"]["token"].as_str().is_some(),
        "meta carries token"
    );
    assert!(body["meta"]["session"].is_object(), "meta carries session");

    let row: (String, bool) =
        sqlx::query_as(r#"SELECT email, email_verified FROM users WHERE email = $1"#)
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .expect("user row exists");
    assert_eq!(row.0, email);
    assert!(!row.1, "email should not be verified on signup");
}

/// Table-driven validation: each case is rejected by the handler with a 422
/// JSON:API validation envelope carrying a specific `code` + `source.pointer`
/// for the offending field. Cases share a single `TestApp` because spinning
/// up a Postgres container per case would be wasteful.
#[tokio::test]
async fn sign_up_email_rejects_invalid_input() {
    struct Case {
        name: &'static str,
        body: Value,
        code: &'static str,
        pointer: &'static str,
    }

    let cases = [
        Case {
            name: "email missing @",
            body: json!({ "name": "Alice", "email": "not-an-email", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "email missing domain after @",
            body: json!({ "name": "Alice", "email": "jason@", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "email missing local part",
            body: json!({ "name": "Alice", "email": "@example.com", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "email domain has no TLD",
            body: json!({ "name": "Alice", "email": "alice@example", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "email contains internal whitespace",
            body: json!({ "name": "Alice", "email": "alice @example.com", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "email is empty string",
            body: json!({ "name": "Alice", "email": "", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "email is only whitespace",
            body: json!({ "name": "Alice", "email": "   ", "password": "long-enough-pw" }),
            code: "invalid_email",
            pointer: "/data/attributes/email",
        },
        Case {
            name: "name is empty string",
            body: json!({ "name": "", "email": "alice@example.test", "password": "long-enough-pw" }),
            code: "required",
            pointer: "/data/attributes/name",
        },
        Case {
            name: "name is only whitespace",
            body: json!({ "name": "   ", "email": "alice@example.test", "password": "long-enough-pw" }),
            code: "required",
            pointer: "/data/attributes/name",
        },
        Case {
            name: "password shorter than 8 chars",
            body: json!({ "name": "Alice", "email": "alice@example.test", "password": "short" }),
            code: "min_length",
            pointer: "/data/attributes/password",
        },
        Case {
            name: "password is empty string",
            body: json!({ "name": "Alice", "email": "alice@example.test", "password": "" }),
            code: "min_length",
            pointer: "/data/attributes/password",
        },
    ];

    // Arrange
    let app = TestApp::spawn().await;

    for case in cases {
        // Act
        let response = app
            .client
            .post(app.url("/api/auth/sign-up/email"))
            .json(&case.body)
            .send()
            .await
            .expect("request completes");

        // Assert
        let status = response.status();
        assert_jsonapi_content_type(&response);
        let body: Value = response.json().await.expect("json body");
        assert_eq!(
            status, 422,
            "case {:?}: expected 422, got {} (body={body})",
            case.name, status
        );
        assert_eq!(
            body["errors"][0]["status"].as_str(),
            Some("422"),
            "case {:?}: status field (body={body})",
            case.name
        );
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some(case.code),
            "case {:?}: expected code {} (body={body})",
            case.name,
            case.code
        );
        assert_eq!(
            body["errors"][0]["source"]["pointer"].as_str(),
            Some(case.pointer),
            "case {:?}: expected pointer {} (body={body})",
            case.name,
            case.pointer
        );
    }
}

#[tokio::test]
async fn sign_up_email_rejects_missing_fields() {
    // Arrange
    let app = TestApp::spawn().await;

    // Act — body is valid JSON but missing the required `password` field, so
    // the `JsonBody` extractor rejects it before the handler runs.
    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({ "name": "Alice", "email": "alice@example.test" }))
        .send()
        .await
        .expect("request completes");

    // Assert — JSON:API 400 envelope, not axum's default text/plain 422.
    assert_eq!(response.status(), 400, "expected 400 Bad Request");
    assert_jsonapi_content_type(&response);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_JSON"));
    assert!(
        body["errors"][0]["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("password"),
        "detail should mention the missing field, got {body}"
    );
}

#[tokio::test]
async fn sign_up_email_rejects_empty_body() {
    // Arrange
    let app = TestApp::spawn().await;

    // Act
    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .header("content-type", "application/json")
        .body("")
        .send()
        .await
        .expect("request completes");

    // Assert — empty body → JSON:API 400 `INVALID_JSON`.
    assert_eq!(response.status(), 400);
    assert_jsonapi_content_type(&response);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_JSON"));
}

#[tokio::test]
async fn sign_up_email_rejects_duplicate_email_without_leaking() {
    // Arrange — a duplicate signup must look identical to any other rejected
    // email input, so an unauthenticated caller can't enumerate accounts.
    let app = TestApp::spawn().await;
    let email = format!("dup-{}@example.test", Uuid::new_v4());
    let body = json!({
        "name": "Alice Example",
        "email": email,
        "password": "correct-horse-battery-staple",
    });
    let first = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&body)
        .send()
        .await
        .expect("first request completes");
    assert_eq!(first.status(), 200, "first signup should succeed");

    // Act — same email a second time.
    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&body)
        .send()
        .await
        .expect("second request completes");

    // Assert — same envelope as an invalid email format, with no hint that
    // the address already exists.
    assert_eq!(response.status(), 422);
    assert_jsonapi_content_type(&response);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("invalid_email"));
    assert_eq!(
        body["errors"][0]["title"].as_str(),
        Some("Validation Error")
    );
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/email")
    );
    let payload = serde_json::to_string(&body).expect("serialize body");
    let lower = payload.to_lowercase();
    assert!(
        !lower.contains("already") && !lower.contains("taken") && !lower.contains("registered"),
        "response must not hint at account existence, got {body}"
    );
}

#[tokio::test]
async fn unknown_route_returns_jsonapi_404() {
    let app = TestApp::spawn().await;

    let response = app
        .client
        .get(app.url("/api/auth/this-route-does-not-exist"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 404);
    assert_jsonapi_content_type(&response);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("NOT_FOUND"));
}

#[tokio::test]
async fn wrong_method_returns_jsonapi_405() {
    let app = TestApp::spawn().await;

    let response = app
        .client
        .get(app.url("/api/auth/sign-up/email")) // sign-up is POST-only
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 405);
    assert_jsonapi_content_type(&response);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("METHOD_NOT_ALLOWED")
    );
}

/// A successful signup writes a complete footprint: the user, a credential
/// (`provider_id='credential'`) password row, one session whose token matches
/// `meta.token`, and one initial api-key owned by the user. Locks the side
/// effects the handler must preserve.
#[tokio::test]
async fn sign_up_email_creates_credential_session_and_initial_key() {
    let app = TestApp::spawn().await;
    let email = format!("footprint-{}@example.test", Uuid::new_v4());

    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice Example",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .expect("signup completes");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    let user_id = Uuid::parse_str(body["data"]["id"].as_str().expect("data.id")).unwrap();
    let meta_token = body["meta"]["token"]
        .as_str()
        .expect("meta.token")
        .to_owned();

    // Credential account row with a non-empty password hash.
    let hash: String = sqlx::query_scalar(
        "SELECT password FROM accounts WHERE user_id = $1 AND provider_id = 'credential'",
    )
    .bind(user_id)
    .fetch_one(&app.pool)
    .await
    .expect("credential account row exists");
    assert!(!hash.is_empty(), "credential password hash is stored");

    // Exactly one session, and its token is the one returned to the client.
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count sessions");
    assert_eq!(sessions, 1, "exactly one session on signup");
    let db_token: String = sqlx::query_scalar("SELECT token FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("session row");
    assert_eq!(db_token, meta_token, "session token matches meta.token");

    // One initial api-key owned by the new user.
    let keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_keys WHERE reference_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count api keys");
    assert_eq!(keys, 1, "signup mints one initial api-key");
}
