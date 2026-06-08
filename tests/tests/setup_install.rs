//! Integration tests for the one-shot install endpoint
//! `POST /v1/metadata/setup`.
//!
//! The console-issued install JWT is verified against a JWKS document served by
//! a `wiremock` mock (the same stubbing approach the OAuth tests use). An
//! Ed25519 keypair is generated per test; the public half is published as an
//! OKP JWK, the private half signs the install tokens.
//!
//! Coverage:
//! - missing console config *and* no setup token → 503 `setup_not_configured`
//! - wrong `aud` / wrong `sub` / missing header / HS256 alg → 401
//! - invalid email / short password / over-long name → 400
//! - success → 201 with a usable admin token + stamped setup row
//! - second call → 409 `already_installed`
//! - concurrent calls → exactly one 201, the rest 409
//! - static setup token: correct bearer installs; wrong/missing → 401; second
//!   call → 409; a token set alongside the console doesn't break the JWT path

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use snaapi_integration_tests::{SpawnOptions, TestApp};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const JSONAPI_CT: &str = "application/vnd.api+json";
const KID: &str = "test-install-key";
const PASSWORD: &str = "correct horse battery staple";

/// Ed25519 keypair for signing install tokens, plus a matching OKP JWK set.
struct TestKey {
    pkcs8: Vec<u8>,
    public: Vec<u8>,
}

impl TestKey {
    fn generate() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("generate pkcs8");
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse pkcs8");
        Self {
            pkcs8: pkcs8.as_ref().to_vec(),
            public: kp.public_key().as_ref().to_vec(),
        }
    }

    /// JWKS document advertising this key as an `EdDSA` signing key.
    fn jwk_set(&self) -> Value {
        json!({
            "keys": [{
                "kty": "OKP",
                "crv": "Ed25519",
                "x": URL_SAFE_NO_PAD.encode(&self.public),
                "kid": KID,
                "alg": "EdDSA",
                "use": "sig",
            }]
        })
    }

    /// Sign an `EdDSA` install token with the given issuer/audience/subject.
    fn sign(&self, iss: &str, aud: &str, sub: &str) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs();
        let claims = json!({ "iss": iss, "aud": aud, "sub": sub, "iat": now, "exp": now + 300 });
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = Some(KID.to_owned());
        encode(&header, &claims, &EncodingKey::from_ed_der(&self.pkcs8)).expect("sign jwt")
    }
}

/// The canonical good token: issuer `snaapi-console`, audience = this API's id,
/// subject `install`.
fn valid_token(key: &TestKey, api_id: Uuid) -> String {
    key.sign("snaapi-console", &api_id.to_string(), "install")
}

/// Spawn a fresh (not-yet-installed) app whose install endpoint trusts `key`'s
/// JWKS and expects audience `api_id`.
async fn spawn_setup(api_id: Uuid, key: &TestKey) -> (TestApp, MockServer) {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/jwks.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(key.jwk_set()))
        .mount(&mock)
        .await;

    let app = TestApp::spawn_opts(SpawnOptions {
        setup_initially_ready: false,
        install_config: metadata::InstallConfig {
            console_url: Some(mock.uri()),
            api_id: Some(api_id),
            ..Default::default()
        },
        ..Default::default()
    })
    .await;
    (app, mock)
}

fn body(name: &str, email: &str, password: &str) -> Value {
    json!({ "name": name, "email": email, "password": password })
}

async fn post_setup(app: &TestApp, token: Option<&str>, body: &Value) -> reqwest::Response {
    let mut req = app.client.post(app.url("/v1/metadata/setup")).json(body);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    req.send().await.expect("setup request completes")
}

// -- Config / token failures ------------------------------------------------

#[tokio::test]
async fn missing_console_config_returns_503() {
    // No console_url / api_id configured: endpoint can't verify tokens.
    let app = TestApp::spawn_opts(SpawnOptions {
        setup_initially_ready: false,
        ..Default::default()
    })
    .await;

    let resp = post_setup(&app, None, &body("Admin", "admin@example.com", PASSWORD)).await;
    assert_eq!(resp.status(), 503);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "setup_not_configured");
}

#[tokio::test]
async fn wrong_audience_returns_401() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;

    let token = key.sign("snaapi-console", &Uuid::new_v4().to_string(), "install");
    let resp = post_setup(
        &app,
        Some(&token),
        &body("Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn wrong_subject_returns_401() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;

    // `sub` is "setup", not the required "install".
    let token = key.sign("snaapi-console", &api_id.to_string(), "setup");
    let resp = post_setup(
        &app,
        Some(&token),
        &body("Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn missing_authorization_header_returns_401() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;

    let resp = post_setup(&app, None, &body("Admin", "admin@example.com", PASSWORD)).await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn hs256_token_returns_401() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;

    // Forge an HS256 token carrying the right kid/claims — the EdDSA-only
    // allow-list must reject it before any signature check.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "iss": "snaapi-console",
        "aud": api_id.to_string(),
        "sub": "install",
        "iat": now,
        "exp": now + 300,
    });
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(KID.to_owned());
    let token = encode(
        &header,
        &claims,
        &EncodingKey::from_secret(b"attacker-secret"),
    )
    .unwrap();

    let resp = post_setup(
        &app,
        Some(&token),
        &body("Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

// -- Body validation failures ----------------------------------------------

#[tokio::test]
async fn invalid_email_returns_400() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let resp = post_setup(&app, Some(&token), &body("Admin", "not-an-email", PASSWORD)).await;
    assert_eq!(resp.status(), 400);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "bad_request");
}

#[tokio::test]
async fn short_password_returns_400() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let resp = post_setup(
        &app,
        Some(&token),
        &body("Admin", "admin@example.com", "short"),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "bad_request");
}

#[tokio::test]
async fn over_long_name_returns_400() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let long_name = "a".repeat(256);
    let resp = post_setup(
        &app,
        Some(&token),
        &body(&long_name, "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "bad_request");
}

// -- Success + idempotency --------------------------------------------------

#[tokio::test]
async fn success_creates_admin_and_opens_registry() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let resp = post_setup(
        &app,
        Some(&token),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 201);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some(JSONAPI_CT)
    );
    let doc: Value = resp.json().await.unwrap();
    let api_token = doc["meta"]["token"].as_str().expect("meta.token");
    assert!(api_token.starts_with("sna_"), "token: {api_token}");
    assert_eq!(doc["data"]["attributes"]["role"], "admin");

    // The setup row is stamped.
    let stamped: bool = sqlx::query_scalar("SELECT installed_at IS NOT NULL FROM setup")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(stamped, "installed_at should be stamped");

    // The admin can sign in with the supplied password.
    let signin = app
        .client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": "admin@example.com", "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(signin.status(), 200, "admin should be able to sign in");

    // The returned API token is a working admin bearer credential: the
    // previously-gated registry is now open to it.
    let listing = app
        .client
        .get(app.url("/v1/metadata/resources"))
        .bearer_auth(api_token)
        .send()
        .await
        .unwrap();
    assert_eq!(listing.status(), 200, "registry should be open post-setup");
}

#[tokio::test]
async fn second_call_returns_409() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let first = post_setup(
        &app,
        Some(&token),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(first.status(), 201);

    let second = post_setup(
        &app,
        Some(&token),
        &body("Other Admin", "other@example.com", PASSWORD),
    )
    .await;
    assert_eq!(second.status(), 409);
    let doc: Value = second.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "already_installed");
}

#[tokio::test]
async fn concurrent_calls_only_one_succeeds() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);
    let payload = body("Site Admin", "admin@example.com", PASSWORD);

    // Fire two install requests at once; the advisory lock must serialize them
    // so exactly one wins and the other sees the committed row → 409.
    let (a, b) = tokio::join!(
        post_setup(&app, Some(&token), &payload),
        post_setup(&app, Some(&token), &payload),
    );

    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409], "exactly one install should succeed");
}

// -- The gate covers the data plane and auth surface, not just metadata ------

#[tokio::test]
async fn auth_and_data_plane_gated_until_setup() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (app, _mock) = spawn_setup(api_id, &key).await;

    // Pre-setup: the auth surface is closed.
    let signup = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({ "name": "Nobody", "email": "nobody@example.com", "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(signup.status(), 503, "sign-up should be gated pre-setup");
    let doc: Value = signup.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "setup_required");

    // Pre-setup: the data plane is closed too.
    let data = app.client.get(app.url("/v1/widgets")).send().await.unwrap();
    assert_eq!(data.status(), 503, "data plane should be gated pre-setup");

    // Health stays open regardless of setup state.
    let health = app.client.get(app.url("/healthz")).send().await.unwrap();
    assert_eq!(health.status(), 200, "health must work pre-setup");

    // Run setup, then the auth surface opens.
    let token = valid_token(&key, api_id);
    let installed = post_setup(
        &app,
        Some(&token),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(installed.status(), 201);

    let signup_after = app
        .client
        .post(app.url("/api/auth/sign-up/email"))
        .json(&json!({ "name": "Member", "email": "member@example.com", "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        signup_after.status(),
        200,
        "sign-up should work once setup completes"
    );
}

// -- Static setup token (standalone bootstrap, no console) -------------------

const SETUP_TOKEN: &str = "test-bootstrap-token-do-not-reuse";

/// Spawn a fresh (not-yet-installed) app whose install endpoint accepts the
/// given static setup token and has no console configured.
async fn spawn_setup_token(token: &str) -> TestApp {
    TestApp::spawn_opts(SpawnOptions {
        setup_initially_ready: false,
        install_config: metadata::InstallConfig {
            setup_token: Some(token.to_owned()),
            ..Default::default()
        },
        ..Default::default()
    })
    .await
}

#[tokio::test]
async fn setup_token_installs_and_opens_registry() {
    let app = spawn_setup_token(SETUP_TOKEN).await;

    let resp = post_setup(
        &app,
        Some(SETUP_TOKEN),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let doc: Value = resp.json().await.unwrap();
    let api_token = doc["meta"]["token"].as_str().expect("meta.token");
    assert!(api_token.starts_with("sna_"), "token: {api_token}");
    assert_eq!(doc["data"]["attributes"]["role"], "admin");

    // The minted admin token can reach the now-open registry.
    let listing = app
        .client
        .get(app.url("/v1/metadata/resources"))
        .bearer_auth(api_token)
        .send()
        .await
        .unwrap();
    assert_eq!(listing.status(), 200, "registry should be open post-setup");
}

#[tokio::test]
async fn wrong_setup_token_returns_401() {
    let app = spawn_setup_token(SETUP_TOKEN).await;

    let resp = post_setup(
        &app,
        Some("not-the-token"),
        &body("Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn missing_token_with_setup_token_configured_returns_401() {
    let app = spawn_setup_token(SETUP_TOKEN).await;

    let resp = post_setup(&app, None, &body("Admin", "admin@example.com", PASSWORD)).await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn setup_token_second_call_returns_409() {
    let app = spawn_setup_token(SETUP_TOKEN).await;

    let first = post_setup(
        &app,
        Some(SETUP_TOKEN),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(first.status(), 201);

    let second = post_setup(
        &app,
        Some(SETUP_TOKEN),
        &body("Other Admin", "other@example.com", PASSWORD),
    )
    .await;
    assert_eq!(second.status(), 409);
    let doc: Value = second.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "already_installed");
}

#[tokio::test]
async fn setup_token_alongside_console_keeps_jwt_path_working() {
    // Both a static token and the console are configured. A valid console JWT
    // must still install (the static-token path is additive, not a replacement).
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/jwks.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(key.jwk_set()))
        .mount(&mock)
        .await;

    let app = TestApp::spawn_opts(SpawnOptions {
        setup_initially_ready: false,
        install_config: metadata::InstallConfig {
            console_url: Some(mock.uri()),
            api_id: Some(api_id),
            setup_token: Some(SETUP_TOKEN.to_owned()),
        },
        ..Default::default()
    })
    .await;

    let token = valid_token(&key, api_id);
    let resp = post_setup(
        &app,
        Some(&token),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 201, "valid console JWT should still install");
}
