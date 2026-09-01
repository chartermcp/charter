//! Integration tests for the OAuth 2.0 social-login flow (`.../authorize` → 302 →
//! `.../callback`): PKCE/CSRF, account linking, and provider-abuse failure paths.
//! Provider endpoints are stubbed via `wiremock` so each test runs hermetic and offline.
//!
//! Most scenarios chain `step_*` calls against one shared `TestApp`/`MockServer` pair so a
//! single Postgres testcontainer covers them; each step resets the mock server and uses a
//! fresh cookie client so state doesn't leak between steps. Two scenarios need a different
//! app configuration (a second provider, or `cookie_secure`) and keep their own containers.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, assert_json_api_error, step, unique_email};
use serde_json::json;
use server::{AuthConfig, OAuthProviders, ProviderConfig};
use uuid::Uuid;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn google_provider(mock_url: &str) -> ProviderConfig {
    ProviderConfig {
        client_id: "test-client-id".into(),
        client_secret: "test-client-secret".into(),
        auth_url: format!("{mock_url}/oauth2/auth"),
        token_url: format!("{mock_url}/oauth2/token"),
        userinfo_url: format!("{mock_url}/oauth2/userinfo"),
        scopes: vec!["openid".into(), "email".into(), "profile".into()],
    }
}

async fn spawn_with_google() -> (TestApp, MockServer) {
    let mock = MockServer::start().await;
    let cfg = google_provider(&mock.uri());
    let app = TestApp::spawn_with(move |c: &mut AuthConfig| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
    })
    .await;
    (app, mock)
}

async fn stub_happy_provider(mock: &MockServer, sub: &str, email: &str, verified: bool) {
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        // PKCE evidence: a missing `code_verifier` would mean we silently dropped PKCE.
        .and(body_string_contains("code_verifier="))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "test-access",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "test-refresh",
            "scope": "openid email profile",
        })))
        .mount(mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sub": sub,
            "email": email,
            "email_verified": verified,
            "name": "Alice",
            "picture": "https://example.test/avatar.png",
        })))
        .mount(mock)
        .await;
}

fn state_from(location: &str) -> String {
    let u = url::Url::parse(location).expect("Location is a URL");
    u.query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .expect("Location has a `state` parameter")
}

fn pkce_challenge_from(location: &str) -> String {
    let u = url::Url::parse(location).expect("Location is a URL");
    u.query_pairs()
        .find(|(k, _)| k == "code_challenge")
        .map(|(_, v)| v.into_owned())
        .expect("Location has a `code_challenge`")
}

async fn step_authorize_redirects_with_pkce_and_state(app: &TestApp, mock: &MockServer) {
    step("authorize_redirects_with_pkce_and_state");
    mock.reset().await;
    let client = TestApp::cookie_client();

    let response = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .expect("authorize request");

    assert_eq!(response.status(), 302, "expected 302 redirect");
    let location = response
        .headers()
        .get("location")
        .expect("Location header")
        .to_str()
        .unwrap()
        .to_string();

    let url = url::Url::parse(&location).expect("Location parses");
    assert!(
        url.as_str()
            .starts_with(&format!("{}/oauth2/auth", mock.uri())),
        "Location must point to provider's auth URL, got {location}"
    );

    let mut params: std::collections::HashMap<String, String> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    assert_eq!(params.remove("response_type").as_deref(), Some("code"));
    assert_eq!(
        params.remove("client_id").as_deref(),
        Some("test-client-id")
    );
    assert_eq!(
        params.remove("code_challenge_method").as_deref(),
        Some("S256")
    );
    assert!(params.contains_key("state"), "state param present");
    assert!(
        params
            .get("code_challenge")
            .as_ref()
            .is_some_and(|s| !s.is_empty()),
        "code_challenge param non-empty"
    );

    let redirect_uri = params.remove("redirect_uri").expect("redirect_uri param");
    assert_eq!(
        redirect_uri,
        format!("{}/api/auth/oauth/google/callback", app.base_url)
    );

    let has_state_cookie = response
        .cookies()
        .any(|c| c.name() == "charter_oauth_state");
    assert!(has_state_cookie, "state cookie must be set");
}

async fn step_authorize_two_calls_produce_distinct_state_and_pkce(
    app: &TestApp,
    mock: &MockServer,
) {
    // Every authorize attempt must mint fresh CSRF + PKCE values so a leaked one can't
    // unlock future logins.
    step("authorize_two_calls_produce_distinct_state_and_pkce");
    mock.reset().await;
    let client = TestApp::cookie_client();

    let first = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let second = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    let loc_1 = first
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let loc_2 = second
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    assert_ne!(state_from(&loc_1), state_from(&loc_2));
    assert_ne!(pkce_challenge_from(&loc_1), pkce_challenge_from(&loc_2));
}

async fn step_callback_without_state_cookie_returns_400(app: &TestApp, mock: &MockServer) {
    step("callback_without_state_cookie_returns_400");
    mock.reset().await;

    // Fresh cookie-less client: never hit /authorize, so no state cookie.
    let anon = TestApp::cookie_client();

    let response = anon
        .get(app.url("/api/auth/oauth/google/callback?code=foo&state=bar"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
}

async fn step_callback_csrf_state_mismatch_clears_cookie_and_400s(
    app: &TestApp,
    mock: &MockServer,
) {
    step("callback_csrf_state_mismatch_clears_cookie_and_400s");
    mock.reset().await;
    let client = TestApp::cookie_client();

    let _auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    let response = client
        .get(app.url("/api/auth/oauth/google/callback?code=any&state=tampered-state"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
    // Cleared so an attacker can't replay the same compromised token.
    let cleared = response
        .cookies()
        .find(|c| c.name() == "charter_oauth_state")
        .map(|c| c.value().to_string());
    assert!(
        matches!(cleared.as_deref(), Some("")),
        "state cookie must be cleared (got {cleared:?})"
    );
}

async fn step_callback_provider_error_response_returns_400(app: &TestApp, mock: &MockServer) {
    step("callback_provider_error_response_returns_400");
    mock.reset().await;
    let client = TestApp::cookie_client();

    let _auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    // error=access_denied means we never invoke the token endpoint — nothing to stub.
    let response = client
        .get(app.url(
            "/api/auth/oauth/google/callback?error=access_denied&error_description=attacker+payload+%3Cscript%3Ealert%281%29%3C%2Fscript%3E",
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);

    let cleared = response
        .cookies()
        .find(|c| c.name() == "charter_oauth_state")
        .map(|c| c.value().to_string());
    assert!(
        matches!(cleared.as_deref(), Some("")),
        "state cookie must be cleared on provider error (got {cleared:?})"
    );

    // Never echo attacker-controlled `error`/`error_description` into the response body.
    let body = response.text().await.unwrap();
    assert!(
        !body.contains("attacker"),
        "provider error_description must not appear in response body, got: {body}"
    );
    assert!(
        !body.contains("<script"),
        "provider error_description must not appear in response body, got: {body}"
    );
    assert!(
        !body.contains("access_denied"),
        "provider error code must not appear in response body, got: {body}"
    );
}

async fn step_callback_token_endpoint_failure_returns_401(app: &TestApp, mock: &MockServer) {
    step("callback_token_endpoint_failure_returns_401");
    mock.reset().await;
    let client = TestApp::cookie_client();

    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(500))
        .mount(mock)
        .await;

    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=anything&state={state}"
        )))
        .send()
        .await
        .unwrap();

    let status = response.status();
    let body = assert_json_api_error(response, 401).await;
    assert_eq!(status, 401);
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("INVALID_CREDENTIALS")
    );
}

async fn step_callback_userinfo_endpoint_failure_returns_401(app: &TestApp, mock: &MockServer) {
    step("callback_userinfo_endpoint_failure_returns_401");
    mock.reset().await;
    let client = TestApp::cookie_client();

    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ok",
            "token_type": "Bearer",
        })))
        .mount(mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(500))
        .mount(mock)
        .await;

    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=anything&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
}

async fn step_callback_userinfo_missing_email_returns_401(app: &TestApp, mock: &MockServer) {
    step("callback_userinfo_missing_email_returns_401");
    mock.reset().await;
    let client = TestApp::cookie_client();

    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ok",
            "token_type": "Bearer",
        })))
        .mount(mock)
        .await;
    // Missing `email` → the parser rejects it.
    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sub": "google-uid-noemail",
            "name": "Alice"
        })))
        .mount(mock)
        .await;

    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=any&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
}

async fn step_callback_creates_user_and_session(app: &TestApp, mock: &MockServer) {
    step("callback_creates_user_and_session");
    mock.reset().await;
    let client = TestApp::cookie_client();
    let email = unique_email("oauth");
    stub_happy_provider(mock, "google-uid-1", &email, true).await;

    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let cb = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=test-code&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(cb.status(), 302, "successful callback must 302");
    assert_eq!(
        cb.headers().get("location").unwrap().to_str().unwrap(),
        app.base_url,
        "redirects to base_url when no callbackURL was supplied"
    );

    let has_session = cb
        .cookies()
        .any(|c| c.name() == "charter_auth_session_token");
    assert!(has_session, "session cookie set on successful callback");

    let cleared_state = cb
        .cookies()
        .find(|c| c.name() == "charter_oauth_state")
        .map(|c| c.value().to_string());
    assert!(
        matches!(cleared_state.as_deref(), Some("")),
        "state cookie must be cleared (got {cleared_state:?})"
    );

    let user_row: (Uuid, bool, Option<String>) =
        sqlx::query_as(r"SELECT id, email_verified, role FROM metadata_users WHERE email = $1")
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let (user_id, verified, role) = user_row;
    assert!(verified, "verified email from provider stored as such");
    assert_eq!(role.as_deref(), Some("user"));

    let account_row: (String, String) =
        sqlx::query_as(r"SELECT provider_id, account_id FROM metadata_accounts WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(account_row.0, "google");
    assert_eq!(account_row.1, "google-uid-1");
}

async fn step_callback_returning_user_keeps_same_account_id(app: &TestApp, mock: &MockServer) {
    step("callback_returning_user_keeps_same_account_id");
    mock.reset().await;
    let client = TestApp::cookie_client();
    let email = unique_email("oauth");
    stub_happy_provider(mock, "google-uid-42", &email, true).await;

    let auth1 = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state1 = state_from(auth1.headers().get("location").unwrap().to_str().unwrap());
    let cb1 = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=c1&state={state1}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(cb1.status(), 302);

    let user_id_1: Uuid = sqlx::query_scalar(r"SELECT id FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let auth2 = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state2 = state_from(auth2.headers().get("location").unwrap().to_str().unwrap());
    let cb2 = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=c2&state={state2}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(cb2.status(), 302);

    let user_id_2: Uuid = sqlx::query_scalar(r"SELECT id FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        user_id_1, user_id_2,
        "second login must keep the same user_id (account lookup by provider id)"
    );

    let user_count: i64 =
        sqlx::query_scalar(r"SELECT COUNT(*) FROM metadata_users WHERE email = $1")
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(user_count, 1);
    let account_count: i64 = sqlx::query_scalar(
        r"SELECT COUNT(*) FROM metadata_accounts WHERE provider_id = 'google' AND account_id = 'google-uid-42'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(account_count, 1);
}

async fn step_callback_refuses_to_link_unverified_email_to_existing_user(
    app: &TestApp,
    mock: &MockServer,
) {
    // An attacker registers `victim@example.test` at the IdP without confirming it, then
    // tries to sign into Charter as the existing victim. Policy: never silently link
    // unless the provider says verified.
    step("callback_refuses_to_link_unverified_email_to_existing_user");
    mock.reset().await;
    let client = TestApp::cookie_client();
    let email = unique_email("victim");

    let signup = client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Victim",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(signup.status(), 200);

    stub_happy_provider(mock, "attacker-uid", &email, false).await;

    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=any&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(
        response.status(),
        401,
        "must not silently link unverified provider email"
    );

    let linked_count: i64 = sqlx::query_scalar(
        r"SELECT COUNT(*) FROM metadata_accounts WHERE provider_id = 'google' AND account_id = 'attacker-uid'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(linked_count, 0);
}

async fn step_callback_links_verified_oauth_email_to_existing_user(
    app: &TestApp,
    mock: &MockServer,
) {
    step("callback_links_verified_oauth_email_to_existing_user");
    mock.reset().await;
    let client = TestApp::cookie_client();
    let email = unique_email("alice");

    client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .unwrap();
    let existing_id: Uuid = sqlx::query_scalar(r"SELECT id FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    stub_happy_provider(mock, "google-verified-uid", &email, true).await;
    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());
    let cb = client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=any&state={state}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(cb.status(), 302, "verified email may link to existing user");

    // No duplicate user row; the account row binds the existing user to google.
    let user_count: i64 =
        sqlx::query_scalar(r"SELECT COUNT(*) FROM metadata_users WHERE email = $1")
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(user_count, 1, "no duplicate user");

    let linked_user: Uuid = sqlx::query_scalar(
        r"SELECT user_id FROM metadata_accounts WHERE provider_id = 'google' AND account_id = 'google-verified-uid'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(linked_user, existing_id);
}

#[tokio::test]
async fn oauth_google_flows() {
    let (app, mock) = spawn_with_google().await;

    step_authorize_redirects_with_pkce_and_state(&app, &mock).await;
    // PKCE generation itself is unit-covered in
    // `crates/server/src/services/auth/oauth/pkce.rs`; this test is the only coverage
    // for the redirect wiring and per-call cookie minting.
    step_authorize_two_calls_produce_distinct_state_and_pkce(&app, &mock).await;
    step_callback_without_state_cookie_returns_400(&app, &mock).await;
    step_callback_csrf_state_mismatch_clears_cookie_and_400s(&app, &mock).await;
    step_callback_provider_error_response_returns_400(&app, &mock).await;
    step_callback_token_endpoint_failure_returns_401(&app, &mock).await;
    step_callback_userinfo_endpoint_failure_returns_401(&app, &mock).await;
    step_callback_userinfo_missing_email_returns_401(&app, &mock).await;
    step_callback_creates_user_and_session(&app, &mock).await;
    step_callback_returning_user_keeps_same_account_id(&app, &mock).await;
    step_callback_refuses_to_link_unverified_email_to_existing_user(&app, &mock).await;
    step_callback_links_verified_oauth_email_to_existing_user(&app, &mock).await;
}

#[tokio::test]
async fn callback_state_minted_for_other_provider_rejected() {
    // Both providers configured so /authorize on each succeeds.
    let mock_google = MockServer::start().await;
    let mock_github = MockServer::start().await;
    let google_cfg = google_provider(&mock_google.uri());
    let github_cfg = ProviderConfig {
        client_id: "gh-client".into(),
        client_secret: "gh-secret".into(),
        auth_url: format!("{}/login", mock_github.uri()),
        token_url: format!("{}/token", mock_github.uri()),
        userinfo_url: format!("{}/user", mock_github.uri()),
        scopes: vec!["read:user".into()],
    };
    let app = TestApp::spawn_with(move |c: &mut AuthConfig| {
        c.providers = OAuthProviders {
            google: Some(google_cfg),
            github: Some(github_cfg),
        };
    })
    .await;

    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    // Replay the google-minted state against /github/callback: the provider binding
    // must reject it.
    let response = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/github/callback?code=anything&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
}

#[tokio::test]
async fn cookies_are_secure_and_httponly_when_configured() {
    // Guards against a future refactor dropping `.secure()`/`.http_only()` on either
    // cookie's builder.
    let mock = MockServer::start().await;
    let cfg = google_provider(&mock.uri());
    let app = TestApp::spawn_with(move |c: &mut AuthConfig| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
        c.cookie_secure = true;
    })
    .await;

    let email = unique_email("sec");
    stub_happy_provider(&mock, "google-secure-1", &email, true).await;

    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let raw = auth
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .find(|s| s.starts_with("charter_oauth_state="))
        .expect("state cookie present");
    assert!(
        raw.contains("HttpOnly"),
        "state cookie must be HttpOnly, got: {raw}"
    );
    assert!(
        raw.contains("Secure"),
        "state cookie must be Secure when cookie_secure=true, got: {raw}"
    );
    assert!(
        raw.contains("SameSite=Lax"),
        "state cookie must be SameSite=Lax, got: {raw}"
    );

    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());
    let cb = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=ok&state={state}"
        )))
        .send()
        .await
        .unwrap();
    let session_raw = cb
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .find(|s| s.starts_with("charter_auth_session_token="))
        .expect("session cookie set");
    assert!(
        session_raw.contains("HttpOnly"),
        "session cookie HttpOnly missing: {session_raw}"
    );
    assert!(
        session_raw.contains("Secure"),
        "session cookie Secure missing: {session_raw}"
    );
    assert!(
        session_raw.contains("SameSite=Lax"),
        "session cookie SameSite missing: {session_raw}"
    );
}

#[tokio::test]
async fn concurrent_identical_callbacks_create_exactly_one_account() {
    // M7: `upsert_user_and_account` does a check-then-insert against
    // `accounts` (find_by_provider, then create). Firing two callbacks for
    // the same external identity at once used to let both pass the check
    // before either had committed, producing two rows for one identity.
    // `accounts.create` now upserts on `uq_accounts_provider_account`, so
    // this must always resolve to exactly one row.
    //
    // The local user is pre-provisioned via password sign-up so both racing
    // callbacks resolve the *same* `users.find_by_email` hit deterministically
    // and only the `accounts` insert races — isolating the M7 race from the
    // separate (pre-existing, out of scope here) race on `users.create` that
    // two brand-new-email callbacks would also hit.
    let (app, mock) = spawn_with_google().await;
    let client = TestApp::cookie_client();
    let email = unique_email("oauth-race");
    let sub = "google-uid-race";

    client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Race",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .unwrap();
    let existing_id: Uuid = sqlx::query_scalar(r"SELECT id FROM metadata_users WHERE email = $1")
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    stub_happy_provider(&mock, sub, &email, true).await;

    let auth = client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let callback_url = app.url(&format!(
        "/api/auth/oauth/google/callback?code=test-code&state={state}"
    ));

    // The state cookie is a stateless signed cookie (not consumed
    // server-side), so replaying it concurrently is a faithful race: both
    // requests reach `upsert_user_and_account` for the same identity before
    // either has necessarily committed its insert.
    let (first, second) = tokio::join!(
        client.get(&callback_url).send(),
        client.get(&callback_url).send()
    );

    assert_eq!(first.unwrap().status(), 302, "first callback must succeed");
    assert_eq!(
        second.unwrap().status(),
        302,
        "second callback must also succeed, not error out on the race"
    );

    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM metadata_accounts WHERE provider_id = 'google' AND account_id = $1",
    )
    .bind(sub)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(
        count, 1,
        "concurrent identical callbacks must resolve to exactly one account row"
    );

    let linked_user: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM metadata_accounts WHERE provider_id = 'google' AND account_id = $1",
    )
    .bind(sub)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(
        linked_user, existing_id,
        "the surviving account row must still point at the pre-existing user"
    );
}

#[tokio::test]
async fn oauth_state_cookie_is_encrypted_not_just_signed() {
    // M5: the state cookie carries the PKCE verifier. A merely-signed cookie is tamper-proof
    // but still readable by anyone holding it — signing authenticates, it doesn't hide. The
    // cookie must be encrypted (`PrivateCookieJar`) so the verifier isn't sitting in plaintext
    // in a value a browser extension, proxy log, or XSS payload could read off the wire.
    let (app, mock) = spawn_with_google().await;
    mock.reset().await;

    let response = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    let raw = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .find(|s| s.starts_with("charter_oauth_state="))
        .expect("state cookie present");

    // Decrypting with the app's own key proves the verifier really is in there...
    let decrypted = app.decrypt_private_cookie(&raw);
    assert!(
        decrypted.contains("pkce_verifier"),
        "decrypted cookie should carry the pkce_verifier field, got {decrypted}"
    );
    assert!(
        decrypted.contains("google"),
        "decrypted cookie should carry the provider, got {decrypted}"
    );

    // ...but the raw wire value never does, unlike a plain signed cookie whose payload is
    // just base64 next to its signature.
    assert!(
        !raw.contains("pkce_verifier"),
        "state cookie wire value must not leak field names in plaintext, got {raw}"
    );
    assert!(
        !raw.contains("google"),
        "state cookie wire value must not leak the provider in plaintext, got {raw}"
    );
    assert!(
        !raw.contains("redirect_to"),
        "state cookie wire value must not leak field names in plaintext, got {raw}"
    );
}
