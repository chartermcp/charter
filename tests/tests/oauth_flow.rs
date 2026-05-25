//! Integration tests for the OAuth 2.0 social-login flow:
//! `GET /api/auth/oauth/{provider}/authorize` → 302 → `GET /api/auth/oauth/{provider}/callback`.
//!
//! Provider endpoints are stubbed via `wiremock` so each test runs hermetic
//! and offline. Coverage:
//!
//! Success paths
//! - authorize returns 302 with PKCE + CSRF state in the URL
//! - callback completes the code exchange, creates user+account+session, and
//!   redirects to the configured callback URL
//! - subsequent logins keep the same user id (account-linking by provider)
//! - new users get the configured default role
//!
//! Failure paths (request shape)
//! - missing/unknown/disabled provider → 400
//! - untrusted `callbackURL` → 400 (open-redirect defense)
//! - callback without `code` / without `state` → 400
//! - callback without the state cookie → 400
//!
//! Failure paths (CSRF / provider abuse)
//! - state mismatch → 400 with cookie cleared
//! - state minted for one provider replayed on another → 400
//! - provider returns `error=access_denied` → 400 with cookie cleared
//! - token endpoint 500 → 401
//! - userinfo endpoint 500 → 401
//! - userinfo missing email → 401
//! - account linking refused when provider says `email_verified=false`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use auth::{AuthConfig, OAuthProviders, ProviderConfig};
use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const JSONAPI_CT: &str = "application/vnd.api+json";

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

/// Spin up `TestApp` with Google configured against a wiremock mock server.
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

/// Stub the standard "happy" token + userinfo responses.
async fn stub_happy_provider(mock: &MockServer, sub: &str, email: &str, verified: bool) {
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        // Confirm the verifier was sent (PKCE evidence) — a missing
        // `code_verifier` here would mean we silently dropped PKCE.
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

fn assert_jsonapi(response: &reqwest::Response) {
    let ct = response
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        ct.starts_with(JSONAPI_CT),
        "expected {JSONAPI_CT}, got {ct:?}"
    );
}

// =====================================================================
// Success paths
// =====================================================================

#[tokio::test]
async fn authorize_redirects_with_pkce_and_state() {
    let (app, mock) = spawn_with_google().await;

    let response = app
        .client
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

    // State cookie was set so /callback can verify it later.
    let has_state_cookie = response.cookies().any(|c| c.name() == "snaapi_oauth_state");
    assert!(has_state_cookie, "state cookie must be set");
}

#[tokio::test]
async fn authorize_two_calls_produce_distinct_state_and_pkce() {
    // Defense-in-depth check: every authorize attempt must mint fresh CSRF +
    // PKCE values so a leaked one doesn't unlock future logins.
    let (app, _mock) = spawn_with_google().await;

    let first = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let second = app
        .client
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

#[tokio::test]
async fn callback_creates_user_and_session() {
    let (app, mock) = spawn_with_google().await;
    let email = format!("oauth-{}@example.test", Uuid::new_v4());
    stub_happy_provider(&mock, "google-uid-1", &email, true).await;

    // 1. authorize → grab state from Location + cookie auto-saved by the
    //    cookie store on `app.client`.
    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    // 2. callback (with cookie + matching state). Provider sends `code`.
    let cb = app
        .client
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
        .any(|c| c.name() == "snaapi_auth_session_token");
    assert!(has_session, "session cookie set on successful callback");

    let cleared_state = cb
        .cookies()
        .find(|c| c.name() == "snaapi_oauth_state")
        .map(|c| c.value().to_string());
    assert!(
        matches!(cleared_state.as_deref(), Some("")),
        "state cookie must be cleared (got {cleared_state:?})"
    );

    // 3. Database: user + account rows exist.
    let user_row: (Uuid, bool, Option<String>) =
        sqlx::query_as(r#"SELECT id, "email_verified", role FROM "user" WHERE email = $1"#)
            .bind(&email)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let (user_id, verified, role) = user_row;
    assert!(verified, "verified email from provider stored as such");
    assert_eq!(role.as_deref(), Some("user"));

    let account_row: (String, String) =
        sqlx::query_as(r#"SELECT "providerId", "accountId" FROM account WHERE "userId" = $1"#)
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(account_row.0, "google");
    assert_eq!(account_row.1, "google-uid-1");
}

#[tokio::test]
async fn callback_returning_user_keeps_same_account_id() {
    let (app, mock) = spawn_with_google().await;
    let email = format!("oauth-{}@example.test", Uuid::new_v4());
    stub_happy_provider(&mock, "google-uid-42", &email, true).await;

    // First sign-in: creates user.
    let auth1 = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state1 = state_from(auth1.headers().get("location").unwrap().to_str().unwrap());
    let cb1 = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=c1&state={state1}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(cb1.status(), 302);

    let user_id_1: Uuid = sqlx::query_scalar(r#"SELECT id FROM "user" WHERE email = $1"#)
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // Second sign-in: must reuse the same row.
    let auth2 = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state2 = state_from(auth2.headers().get("location").unwrap().to_str().unwrap());
    let cb2 = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=c2&state={state2}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(cb2.status(), 302);

    let user_id_2: Uuid = sqlx::query_scalar(r#"SELECT id FROM "user" WHERE email = $1"#)
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        user_id_1, user_id_2,
        "second login must keep the same user_id (account lookup by provider id)"
    );

    // Exactly one user row and one account row.
    let user_count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "user" WHERE email = $1"#)
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1);
    let account_count: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM account WHERE "providerId" = 'google' AND "accountId" = 'google-uid-42'"#,
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(account_count, 1);
}

// =====================================================================
// Failure paths — request shape
// =====================================================================

#[tokio::test]
async fn authorize_unknown_provider_returns_400() {
    let (app, _mock) = spawn_with_google().await;

    let response = app
        .client
        .get(app.url("/api/auth/oauth/myspace/authorize"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
    assert_jsonapi(&response);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["errors"][0]["code"].as_str(), Some("BAD_REQUEST"));
}

#[tokio::test]
async fn authorize_unconfigured_provider_returns_400() {
    // Test spawned with Google only — GitHub config is None.
    let (app, _mock) = spawn_with_google().await;

    let response = app
        .client
        .get(app.url("/api/auth/oauth/github/authorize"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
    assert_jsonapi(&response);
}

#[tokio::test]
async fn authorize_rejects_untrusted_callback_url() {
    // US-022: open-redirect defense. A request for callbackURL=https://evil
    // must be refused, never echoed into Location.
    let (app, _mock) = spawn_with_google().await;

    let response = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize?callbackURL=https://evil.example/landing"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
    assert_jsonapi(&response);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["errors"][0]["code"].as_str(), Some("BAD_REQUEST"));
}

#[tokio::test]
async fn authorize_accepts_trusted_callback_url() {
    let mock = MockServer::start().await;
    let cfg = google_provider(&mock.uri());
    let app = TestApp::spawn_with(move |c: &mut AuthConfig| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
        c.trusted_origins = vec!["https://app.example.com".into()];
    })
    .await;

    let response = app
        .client
        .get(
            app.url("/api/auth/oauth/google/authorize?callbackURL=https://app.example.com/welcome"),
        )
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 302, "trusted origin must 302");
}

#[tokio::test]
async fn callback_missing_code_returns_400() {
    let (app, _mock) = spawn_with_google().await;

    // Get a valid cookie + state via /authorize, so we don't bail on the
    // earlier "missing state cookie" check.
    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = app
        .client
        .get(app.url(&format!("/api/auth/oauth/google/callback?state={state}")))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
}

#[tokio::test]
async fn callback_missing_state_returns_400() {
    let (app, _mock) = spawn_with_google().await;
    // Establish the state cookie so we're past the "cookie missing" check.
    let _auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    let response = app
        .client
        .get(app.url("/api/auth/oauth/google/callback?code=foo"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
}

#[tokio::test]
async fn callback_without_state_cookie_returns_400() {
    let (app, _mock) = spawn_with_google().await;

    // Fresh cookie-less client: never hit /authorize, so no state cookie.
    let anon = reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let response = anon
        .get(app.url("/api/auth/oauth/google/callback?code=foo&state=bar"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
}

// =====================================================================
// Failure paths — CSRF / provider abuse
// =====================================================================

#[tokio::test]
async fn callback_csrf_state_mismatch_clears_cookie_and_400s() {
    let (app, _mock) = spawn_with_google().await;

    let _auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    let response = app
        .client
        .get(app.url("/api/auth/oauth/google/callback?code=any&state=tampered-state"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
    // After a CSRF rejection the state cookie must be cleared so an attacker
    // can't replay the same compromised token.
    let cleared = response
        .cookies()
        .find(|c| c.name() == "snaapi_oauth_state")
        .map(|c| c.value().to_string());
    assert!(
        matches!(cleared.as_deref(), Some("")),
        "state cookie must be cleared (got {cleared:?})"
    );
}

#[tokio::test]
async fn callback_state_minted_for_other_provider_rejected() {
    // Spin up with BOTH providers so /authorize on each succeeds.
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

    // Authorize as Google — state cookie now says provider=google.
    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    // Replay against /github/callback with the same state. The provider
    // binding must reject.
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
async fn callback_provider_error_response_returns_400() {
    let (app, _mock) = spawn_with_google().await;
    let _auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();

    // Provider sends error=access_denied instead of a code. We never invoke
    // the token endpoint in this branch — there's nothing to stub.
    let response = app
        .client
        .get(app.url(
            "/api/auth/oauth/google/callback?error=access_denied&error_description=attacker+payload+%3Cscript%3Ealert%281%29%3C%2Fscript%3E",
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);

    let cleared = response
        .cookies()
        .find(|c| c.name() == "snaapi_oauth_state")
        .map(|c| c.value().to_string());
    assert!(
        matches!(cleared.as_deref(), Some("")),
        "state cookie must be cleared on provider error (got {cleared:?})"
    );

    // Critical: never echo attacker-controlled `error`/`error_description`
    // strings into the response body. They are server-logged only.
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

#[tokio::test]
async fn cookies_are_secure_and_httponly_when_configured() {
    // Defense regression test: a future refactor that drops the `.secure()`
    // or `.http_only()` builder calls on either the session or state cookie
    // must fail this test.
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

    let email = format!("sec-{}@example.test", Uuid::new_v4());
    stub_happy_provider(&mock, "google-secure-1", &email, true).await;

    // /authorize → expect Set-Cookie for state with Secure + HttpOnly + SameSite=Lax.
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
        .find(|s| s.starts_with("snaapi_oauth_state="))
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

    // /callback completes the flow — session cookie should carry the same
    // attributes.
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
        .find(|s| s.starts_with("snaapi_auth_session_token="))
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
async fn callback_token_endpoint_failure_returns_401() {
    let (app, mock) = spawn_with_google().await;

    // Token endpoint returns 500.
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;

    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=anything&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
    assert_jsonapi(&response);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("INVALID_CREDENTIALS")
    );
}

#[tokio::test]
async fn callback_userinfo_endpoint_failure_returns_401() {
    let (app, mock) = spawn_with_google().await;

    // Token succeeds, userinfo 500s.
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ok",
            "token_type": "Bearer",
        })))
        .mount(&mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;

    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=anything&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn callback_userinfo_missing_email_returns_401() {
    let (app, mock) = spawn_with_google().await;

    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ok",
            "token_type": "Bearer",
        })))
        .mount(&mock)
        .await;
    // Userinfo without `email` → our parser rejects.
    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sub": "google-uid-noemail",
            "name": "Alice"
        })))
        .mount(&mock)
        .await;

    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=any&state={state}"
        )))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn callback_refuses_to_link_unverified_email_to_existing_user() {
    // An attacker registers `victim@example.test` at the IdP (without
    // confirming it) and tries to sign into Snaapi as the existing victim.
    // Our policy: never silently link unless the provider says verified.
    let (app, mock) = spawn_with_google().await;
    let email = format!("victim-{}@example.test", Uuid::new_v4());

    // Pre-create a local password user with the targeted email.
    let signup = app
        .client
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

    // OAuth claims the same email but `email_verified: false`.
    stub_happy_provider(&mock, "attacker-uid", &email, false).await;

    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());

    let response = app
        .client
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

    // No google account was created against the existing user.
    let linked_count: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM account WHERE "providerId" = 'google' AND "accountId" = 'attacker-uid'"#,
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(linked_count, 0);
}

#[tokio::test]
async fn callback_links_verified_oauth_email_to_existing_user() {
    let (app, mock) = spawn_with_google().await;
    let email = format!("alice-{}@example.test", Uuid::new_v4());

    // Pre-existing password user.
    app.client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice",
            "email": email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .unwrap();
    let existing_id: Uuid = sqlx::query_scalar(r#"SELECT id FROM "user" WHERE email = $1"#)
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // OAuth login with the same email, verified.
    stub_happy_provider(&mock, "google-verified-uid", &email, true).await;
    let auth = app
        .client
        .get(app.url("/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(auth.headers().get("location").unwrap().to_str().unwrap());
    let cb = app
        .client
        .get(app.url(&format!(
            "/api/auth/oauth/google/callback?code=any&state={state}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(cb.status(), 302, "verified email may link to existing user");

    // No new user row was created, but an account row now binds the existing
    // user to google.
    let user_count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "user" WHERE email = $1"#)
        .bind(&email)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1, "no duplicate user");

    let linked_user: Uuid = sqlx::query_scalar(
        r#"SELECT "userId" FROM account WHERE "providerId" = 'google' AND "accountId" = 'google-verified-uid'"#,
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(linked_user, existing_id);
}
