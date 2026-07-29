//! Integration tests for the OAuth 2.0 social-login flow served by `server`
//! (US-005): `GET /api/auth/oauth/{provider}/authorize` → 302 →
//! `GET /api/auth/oauth/{provider}/callback`.
//!
//! Provider endpoints are stubbed via `wiremock` so each test runs hermetic and
//! offline; the local user/account/session rows land in a throwaway Postgres
//! testcontainer. Mirrors the coverage of the api crate's `oauth_flow.rs`:
//!
//! Success paths
//! - authorize returns 302 with PKCE + CSRF state in the URL + state cookie
//! - callback completes the code exchange, creates user+account+session, and
//!   redirects to the configured callback URL
//! - subsequent logins keep the same user id (account-linking by provider)
//!
//! Failure paths
//! - missing/unknown/disabled provider → 400
//! - untrusted `callbackURL` → 400 (open-redirect defense)
//! - callback without `code` / `state` / state cookie → 400
//! - CSRF state mismatch / cross-provider replay / provider error → 400
//! - token endpoint 500 → 401, userinfo 500 → 401, userinfo missing email → 401
//! - account linking refused when the provider says `email_verified=false`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string,
    clippy::too_many_lines
)]

mod common;

use common::start_db;
use reqwest::redirect::Policy;
use serde_json::{Value, json};
use server::{AuthConfig, OAuthProviders, ProviderConfig};
use tokio::net::TcpListener;
use uuid::Uuid;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const JSONAPI_CT: &str = "application/vnd.api+json";

fn google_cfg(mock_url: &str) -> ProviderConfig {
    ProviderConfig {
        client_id: "test-client-id".into(),
        client_secret: "test-client-secret".into(),
        auth_url: format!("{mock_url}/oauth2/auth"),
        token_url: format!("{mock_url}/oauth2/token"),
        userinfo_url: format!("{mock_url}/oauth2/userinfo"),
        scopes: vec!["openid".into(), "email".into(), "profile".into()],
    }
}

/// Bind an ephemeral port, build `AppState` with a caller-tuned `AuthConfig`
/// (base URL already pinned to the bound address, cookies non-Secure by
/// default), serve the real `server::router`, and return the base URL plus a
/// cookie-storing client that does not auto-follow redirects.
async fn spawn(
    pool: &sqlx::PgPool,
    configure: impl FnOnce(&mut AuthConfig),
) -> (String, reqwest::Client) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    let base_url = format!("http://{address}");

    let mut config = AuthConfig::from_env();
    config.base_url.clone_from(&base_url);
    config.cookie_secure = false;
    config.providers = OAuthProviders::default();
    configure(&mut config);

    let state = server::AppState::with_auth_config(pool.clone(), config);
    let app = server::router(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });

    let client = reqwest::Client::builder()
        .cookie_store(true)
        .redirect(Policy::none())
        .build()
        .expect("build client");
    (base_url, client)
}

/// Stub the standard "happy" token + userinfo responses on `mock`.
async fn stub_happy(mock: &MockServer, sub: &str, email: &str, verified: bool) {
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

fn location_of(resp: &reqwest::Response) -> String {
    resp.headers()
        .get("location")
        .expect("Location header")
        .to_str()
        .expect("Location str")
        .to_owned()
}

fn query_param(location: &str, key: &str) -> Option<String> {
    let u = url::Url::parse(location).expect("Location is a URL");
    u.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn state_from(location: &str) -> String {
    query_param(location, "state").expect("state param")
}

fn has_cookie(resp: &reqwest::Response, name: &str) -> bool {
    resp.cookies().any(|c| c.name() == name)
}

fn cleared_state_cookie(resp: &reqwest::Response) -> Option<String> {
    resp.cookies()
        .find(|c| c.name() == "charter_oauth_state")
        .map(|c| c.value().to_owned())
}

async fn jsonapi_error_code(resp: reqwest::Response) -> Option<String> {
    let body: Value = resp.json().await.ok()?;
    body["errors"][0]["code"].as_str().map(str::to_owned)
}

fn is_jsonapi(resp: &reqwest::Response) -> bool {
    resp.headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|ct| ct.starts_with(JSONAPI_CT))
}

// =====================================================================
// authorize
// =====================================================================

#[tokio::test]
async fn authorize_paths() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());
    let test_db = start_db().await;
    let mock = MockServer::start().await; // only its URI is used (no stubs hit)
    let cfg = google_cfg(&mock.uri());

    let (base_url, client) = spawn(&test_db.pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
    })
    .await;

    // -- 302 with PKCE + state + state cookie -----------------------------
    let resp = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 302, "authorize must 302");
    let location = location_of(&resp);
    assert!(
        location.starts_with(&format!("{}/oauth2/auth", mock.uri())),
        "Location must point to provider's auth URL, got {location}"
    );
    assert_eq!(
        query_param(&location, "response_type").as_deref(),
        Some("code")
    );
    assert_eq!(
        query_param(&location, "client_id").as_deref(),
        Some("test-client-id")
    );
    assert_eq!(
        query_param(&location, "code_challenge_method").as_deref(),
        Some("S256")
    );
    assert!(query_param(&location, "state").is_some(), "state present");
    assert!(
        query_param(&location, "code_challenge").is_some_and(|s| !s.is_empty()),
        "code_challenge non-empty"
    );
    assert_eq!(
        query_param(&location, "redirect_uri").as_deref(),
        Some(format!("{base_url}/api/auth/oauth/google/callback").as_str())
    );
    assert!(has_cookie(&resp, "charter_oauth_state"), "state cookie set");

    // -- two calls produce distinct state + pkce --------------------------
    let first = location_of(
        &client
            .get(format!("{base_url}/api/auth/oauth/google/authorize"))
            .send()
            .await
            .unwrap(),
    );
    let second = location_of(
        &client
            .get(format!("{base_url}/api/auth/oauth/google/authorize"))
            .send()
            .await
            .unwrap(),
    );
    assert_ne!(state_from(&first), state_from(&second));
    assert_ne!(
        query_param(&first, "code_challenge"),
        query_param(&second, "code_challenge")
    );

    // -- unknown provider → 400 jsonapi BAD_REQUEST -----------------------
    let resp = client
        .get(format!("{base_url}/api/auth/oauth/myspace/authorize"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert!(is_jsonapi(&resp));
    assert_eq!(
        jsonapi_error_code(resp).await.as_deref(),
        Some("BAD_REQUEST")
    );

    // -- configured-but-absent provider (github None) → 400 ---------------
    let resp = client
        .get(format!("{base_url}/api/auth/oauth/github/authorize"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert!(is_jsonapi(&resp));

    // -- untrusted callbackURL → 400 (open-redirect defense) --------------
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/authorize?callbackURL=https://evil.example/landing"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert_eq!(
        jsonapi_error_code(resp).await.as_deref(),
        Some("BAD_REQUEST")
    );
}

#[tokio::test]
async fn authorize_accepts_trusted_callback_url() {
    let test_db = start_db().await;
    let mock = MockServer::start().await;
    let cfg = google_cfg(&mock.uri());
    let (base_url, client) = spawn(&test_db.pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
        c.trusted_origins = vec!["https://app.example.com".into()];
    })
    .await;

    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/authorize?callbackURL=https://app.example.com/welcome"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 302, "trusted origin must 302");
}

// =====================================================================
// callback — request shape + CSRF
// =====================================================================

#[tokio::test]
async fn callback_request_shape_and_csrf() {
    let test_db = start_db().await;
    let mock = MockServer::start().await;
    let cfg = google_cfg(&mock.uri());
    let (base_url, client) = spawn(&test_db.pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
    })
    .await;

    // Establish a valid state cookie so we're past the "cookie missing" check.
    let auth = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));

    // -- missing code → 400 ----------------------------------------------
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    // -- missing state → 400 ---------------------------------------------
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=foo"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);

    // -- CSRF state mismatch → 400 + state cookie cleared ----------------
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=any&state=tampered-state"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert_eq!(
        cleared_state_cookie(&resp).as_deref(),
        Some(""),
        "state cookie cleared on CSRF rejection"
    );

    // -- provider error=access_denied → 400 + cleared + not echoed -------
    // Re-authorize first: the CSRF-mismatch response above cleared the state
    // cookie, and `clear_state` only emits a removal `Set-Cookie` when the
    // request actually carried the cookie.
    client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?error=access_denied&error_description=attacker+payload+%3Cscript%3E"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert_eq!(cleared_state_cookie(&resp).as_deref(), Some(""));
    let body = resp.text().await.unwrap();
    assert!(
        !body.contains("attacker"),
        "must not echo error_description"
    );
    assert!(!body.contains("<script"), "must not echo error_description");
    assert!(!body.contains("access_denied"), "must not echo error code");

    // -- no state cookie at all → 400 ------------------------------------
    let anon = reqwest::Client::builder()
        .cookie_store(true)
        .redirect(Policy::none())
        .build()
        .unwrap();
    let resp = anon
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=foo&state=bar"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
}

#[tokio::test]
async fn callback_state_minted_for_other_provider_rejected() {
    let test_db = start_db().await;
    let mock_google = MockServer::start().await;
    let mock_github = MockServer::start().await;
    let google = google_cfg(&mock_google.uri());
    let github = ProviderConfig {
        client_id: "gh-client".into(),
        client_secret: "gh-secret".into(),
        auth_url: format!("{}/login", mock_github.uri()),
        token_url: format!("{}/token", mock_github.uri()),
        userinfo_url: format!("{}/user", mock_github.uri()),
        scopes: vec!["read:user".into()],
    };
    let (base_url, client) = spawn(&test_db.pool, |c| {
        c.providers = OAuthProviders {
            google: Some(google),
            github: Some(github),
        };
    })
    .await;

    // Authorize as Google — state cookie now says provider=google.
    let auth = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));

    // Replay the Google state against /github/callback — provider binding rejects.
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/github/callback?code=anything&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
}

// =====================================================================
// callback — happy path + returning user + secure cookies
// =====================================================================

#[tokio::test]
async fn callback_happy_path_returning_user_and_secure_cookies() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    // ---- happy flow (cookie_secure = false so http round-trips) ----------
    let mock = MockServer::start().await;
    let cfg = google_cfg(&mock.uri());
    let email = format!("oauth-{}@example.test", Uuid::new_v4());
    stub_happy(&mock, "google-uid-1", &email, true).await;

    let (base_url, client) = spawn(pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
    })
    .await;

    let auth = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));

    let cb = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=test-code&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb.status(), 302, "successful callback must 302");
    assert_eq!(
        location_of(&cb),
        base_url,
        "redirects to base_url when no callbackURL supplied"
    );
    assert!(
        has_cookie(&cb, "charter_auth_session_token"),
        "session cookie set on success"
    );
    assert_eq!(
        cleared_state_cookie(&cb).as_deref(),
        Some(""),
        "state cookie cleared on success"
    );

    // DB: user + account rows exist with the provider-reported attributes.
    let (user_id, verified, role): (Uuid, bool, Option<String>) =
        sqlx::query_as("SELECT id, email_verified, role FROM users WHERE email = $1")
            .bind(&email)
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(verified, "verified email stored as such");
    assert_eq!(role.as_deref(), Some("user"));
    let (provider_id, account_id): (String, String) =
        sqlx::query_as("SELECT provider_id, account_id FROM accounts WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(provider_id, "google");
    assert_eq!(account_id, "google-uid-1");

    // ---- returning user keeps the same account/user id -------------------
    let auth2 = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state2 = state_from(&location_of(&auth2));
    let cb2 = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=c2&state={state2}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb2.status(), 302);

    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE email = $1")
        .bind(&email)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1, "no duplicate user on second login");
    let account_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM accounts WHERE provider_id = 'google' AND account_id = 'google-uid-1'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(account_count, 1, "no duplicate account on second login");

    // ---- secure-cookie attributes (cookie_secure = true) -----------------
    let secure_mock = MockServer::start().await;
    let secure_cfg = google_cfg(&secure_mock.uri());
    let (secure_base, secure_client) = spawn(pool, |c| {
        c.providers = OAuthProviders {
            google: Some(secure_cfg),
            github: None,
        };
        c.cookie_secure = true;
    })
    .await;

    let auth = secure_client
        .get(format!("{secure_base}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let raw = auth
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|s| s.starts_with("charter_oauth_state="))
        .expect("state cookie present")
        .to_owned();
    assert!(raw.contains("HttpOnly"), "state cookie HttpOnly: {raw}");
    assert!(raw.contains("Secure"), "state cookie Secure: {raw}");
    assert!(
        raw.contains("SameSite=Lax"),
        "state cookie SameSite=Lax: {raw}"
    );
}

// =====================================================================
// callback — provider abuse / failures
// =====================================================================

#[tokio::test]
async fn callback_token_endpoint_failure_returns_401() {
    let test_db = start_db().await;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;
    let cfg = google_cfg(&mock.uri());
    let (base_url, client) = spawn(&test_db.pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
    })
    .await;

    let auth = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=anything&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    assert!(is_jsonapi(&resp));
    assert_eq!(
        jsonapi_error_code(resp).await.as_deref(),
        Some("INVALID_CREDENTIALS")
    );
}

#[tokio::test]
async fn callback_userinfo_failure_and_missing_email_return_401() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    // -- userinfo 500 -----------------------------------------------------
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ok", "token_type": "Bearer",
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;
    let cfg = google_cfg(&mock.uri());
    let (base_url, client) = spawn(pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg),
            github: None,
        };
    })
    .await;
    let auth = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=any&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401, "userinfo 500 → 401");

    // -- userinfo present but missing email ------------------------------
    let mock2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ok", "token_type": "Bearer",
        })))
        .mount(&mock2)
        .await;
    Mock::given(method("GET"))
        .and(path("/oauth2/userinfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sub": "google-uid-noemail", "name": "Alice",
        })))
        .mount(&mock2)
        .await;
    let cfg2 = google_cfg(&mock2.uri());
    let (base_url2, client2) = spawn(pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg2),
            github: None,
        };
    })
    .await;
    let auth = client2
        .get(format!("{base_url2}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));
    let resp = client2
        .get(format!(
            "{base_url2}/api/auth/oauth/google/callback?code=any&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401, "missing email → 401");
}

// =====================================================================
// callback — account linking by verified email
// =====================================================================

#[tokio::test]
async fn callback_account_linking_respects_email_verification() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    // -- unverified provider email must NOT link to an existing local user
    let victim_email = format!("victim-{}@example.test", Uuid::new_v4());
    let mock_unverified = MockServer::start().await;
    let cfg_unverified = google_cfg(&mock_unverified.uri());
    stub_happy(&mock_unverified, "attacker-uid", &victim_email, false).await;
    let (base_url, client) = spawn(pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg_unverified),
            github: None,
        };
    })
    .await;

    // Pre-create a local password user with the targeted email.
    let signup = client
        .post(format!("{base_url}/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Victim",
            "email": victim_email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(signup.status(), 200);

    let auth = client
        .get(format!("{base_url}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));
    let resp = client
        .get(format!(
            "{base_url}/api/auth/oauth/google/callback?code=any&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        401,
        "must not silently link unverified provider email"
    );
    let linked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM accounts WHERE provider_id = 'google' AND account_id = 'attacker-uid'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(linked, 0, "no google account linked to the victim");

    // -- verified provider email DOES link to an existing local user ------
    let alice_email = format!("alice-{}@example.test", Uuid::new_v4());
    let mock_verified = MockServer::start().await;
    let cfg_verified = google_cfg(&mock_verified.uri());
    stub_happy(&mock_verified, "google-verified-uid", &alice_email, true).await;
    let (base_v, client_v) = spawn(pool, |c| {
        c.providers = OAuthProviders {
            google: Some(cfg_verified),
            github: None,
        };
    })
    .await;

    client_v
        .post(format!("{base_v}/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Alice",
            "email": alice_email,
            "password": "correct-horse-battery-staple",
        }))
        .send()
        .await
        .unwrap();
    let existing_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(&alice_email)
        .fetch_one(pool)
        .await
        .unwrap();

    let auth = client_v
        .get(format!("{base_v}/api/auth/oauth/google/authorize"))
        .send()
        .await
        .unwrap();
    let state = state_from(&location_of(&auth));
    let cb = client_v
        .get(format!(
            "{base_v}/api/auth/oauth/google/callback?code=any&state={state}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb.status(), 302, "verified email may link to existing user");

    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE email = $1")
        .bind(&alice_email)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(user_count, 1, "no duplicate user");
    let linked_user: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM accounts WHERE provider_id = 'google' AND account_id = 'google-verified-uid'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        linked_user, existing_id,
        "account bound to the existing user"
    );
}
