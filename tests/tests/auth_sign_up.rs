//! Integration test: POST /api/auth/sign-up/email — full outside-in flow
//! (HTTP request -> handler -> Postgres write -> cookie response).
//!
//! Steps chain against one shared `TestApp` so a single Postgres testcontainer
//! covers the whole lifecycle. Extractor-level rejections (missing fields,
//! empty body) are pure logic and unit-tested next to the handler in
//! `crates/server/src/handlers/auth/sign_up.rs`; route-level 404/405 are
//! covered by no-DB router unit tests elsewhere.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, assert_json_api_error, step};
use serde_json::{Value, json};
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

async fn step_creates_user_and_sets_session_cookie(app: &TestApp) {
    step("creates_user_and_sets_session_cookie");
    let email = format!("alice-{}@example.test", Uuid::new_v4());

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

    assert_eq!(response.status(), 200, "expected 200 OK");

    let has_session_cookie = response
        .cookies()
        .any(|c| c.name() == "charter_auth_session_token");
    assert!(
        has_session_cookie,
        "Set-Cookie should include charter_auth_session_token"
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
        sqlx::query_as(r"SELECT email, email_verified FROM metadata_users WHERE email = $1")
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .expect("user row exists");
    assert_eq!(row.0, email);
    assert!(!row.1, "email should not be verified on signup");
}

struct WeakPasswordCase {
    name: &'static str,
    body: Value,
    code: &'static str,
    pointer: &'static str,
}

/// Table-driven. Only password cases live here since they depend on the
/// handler's `PasswordPolicy` config; email/name validation is pure logic,
/// unit-tested in `crates/server/src/handlers/auth/inputs.rs`.
async fn step_rejects_weak_password_per_policy(app: &TestApp) {
    step("rejects_weak_password_per_policy");

    let cases = [
        WeakPasswordCase {
            name: "password shorter than 8 chars",
            body: json!({ "name": "Alice", "email": "alice@example.test", "password": "short" }),
            code: "min_length",
            pointer: "/data/attributes/password",
        },
        WeakPasswordCase {
            name: "password is empty string",
            body: json!({ "name": "Alice", "email": "alice@example.test", "password": "" }),
            code: "min_length",
            pointer: "/data/attributes/password",
        },
    ];

    for case in cases {
        let response = app
            .client
            .post(app.url("/api/auth/sign-up/email"))
            .json(&case.body)
            .send()
            .await
            .expect("request completes");

        let status = response.status();
        let body = assert_json_api_error(response, 422).await;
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

async fn step_rejects_duplicate_email_without_leaking(app: &TestApp) {
    step("rejects_duplicate_email_without_leaking");

    // A duplicate signup must look identical to any other rejected email
    // input, so an unauthenticated caller can't enumerate accounts.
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

    let response = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&body)
        .send()
        .await
        .expect("second request completes");

    // Same envelope as an invalid email format, with no hint the address
    // already exists.
    let status = response.status();
    let body = assert_json_api_error(response, 422).await;
    assert_eq!(status, 422);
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

async fn step_creates_credential_session_and_initial_key(app: &TestApp) {
    step("creates_credential_session_and_initial_key");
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

    let hash: String = sqlx::query_scalar(
        "SELECT password FROM metadata_accounts WHERE user_id = $1 AND provider_id = 'credential'",
    )
    .bind(user_id)
    .fetch_one(&app.pool)
    .await
    .expect("credential account row exists");
    assert!(!hash.is_empty(), "credential password hash is stored");

    let sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_sessions WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .expect("count sessions");
    assert_eq!(sessions, 1, "exactly one session on signup");
    let db_token: String =
        sqlx::query_scalar("SELECT token FROM metadata_sessions WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .expect("session row");
    assert_eq!(db_token, meta_token, "session token matches meta.token");

    let keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metadata_api_keys WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&app.pool)
        .await
        .expect("count api keys");
    assert_eq!(keys, 1, "signup mints one initial api-key");
}

/// The pre-check and the insert are separate round-trips, so two simultaneous
/// signups for one address can both get past the pre-check. The loser must hit
/// the unique index and collapse into the same 422 as any other rejected email
/// — not surface a 500.
async fn step_concurrent_duplicate_signups_both_end_in_a_422(app: &TestApp) {
    step("concurrent_duplicate_signups_both_end_in_a_422");

    let email = format!("race-{}@example.test", Uuid::new_v4());
    let body = json!({
        "name": "Alice Example",
        "email": email,
        "password": "correct-horse-battery-staple",
    });

    let send = || {
        TestApp::cookie_client()
            .post(app.url("/api/auth/sign-up/email"))
            .json(&body)
            .send()
    };
    let (first, second) = tokio::join!(send(), send());

    let mut statuses = [
        first.expect("first request completes").status().as_u16(),
        second.expect("second request completes").status().as_u16(),
    ];
    statuses.sort_unstable();
    assert_eq!(
        statuses,
        [200, 422],
        "one signup wins and the loser is rejected, never a 500"
    );

    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .expect("count users");
    assert_eq!(users, 1, "the unique index leaves exactly one user");
}

#[tokio::test]
async fn sign_up_email_lifecycle() {
    let app = TestApp::spawn().await;

    step_creates_user_and_sets_session_cookie(&app).await;
    step_rejects_weak_password_per_policy(&app).await;
    step_rejects_duplicate_email_without_leaking(&app).await;
    step_creates_credential_session_and_initial_key(&app).await;
    step_concurrent_duplicate_signups_both_end_in_a_422(&app).await;
}
