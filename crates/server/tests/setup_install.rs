//! Integration tests for the one-shot install endpoint
//! `POST /v1/metadata/setup`, served by `server` (US-006).
//!
//! The console-issued install JWT is verified against a JWKS document served by
//! a `wiremock` mock. An Ed25519 keypair is generated per test; the public half
//! is published as an OKP JWK, the private half signs the install tokens.
//!
//! Mirrors `tests/tests/setup_install.rs` (which drives the `api` crate),
//! adapted to a Postgres testcontainer + the real `server::router`. Coverage:
//! - missing console config *and* no setup token → 503 `setup_not_configured`
//! - wrong `aud` / missing header / HS256 alg → 401 `invalid_install_token`
//! - invalid email / short password → 400 `bad_request`
//! - success → 201 with a usable admin token, stamped setup row, opened registry
//! - second call → 409 `already_installed`; concurrent → exactly one 201
//! - the gate closes the auth + data planes pre-setup, opens them after
//! - static setup token: correct bearer installs; wrong/missing → 401; second → 409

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

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use common::{TestDb, start_db_uninstalled};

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

/// The canonical good token: issuer `charter-console`, audience = this API's id,
/// subject `install`.
fn valid_token(key: &TestKey, api_id: Uuid) -> String {
    key.sign("charter-console", &api_id.to_string(), "install")
}

/// Boot the real server router (data/auth planes + ungated `/setup`) plus the
/// gated registry, against a not-yet-installed database, using `install`.
async fn spawn(pool: &sqlx::PgPool, install: server::InstallConfig) -> String {
    let state = server::AppState::with_install_config(pool.clone(), install);
    let app = server::router(state.clone()).merge(server::registry_router(state));

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });
    format!("http://{address}")
}

/// Spawn a fresh (not-yet-installed) app whose install endpoint trusts `key`'s
/// JWKS and expects audience `api_id`. Returns the DB (kept alive), the JWKS
/// mock (kept alive), and the base URL.
async fn spawn_setup(api_id: Uuid, key: &TestKey) -> (TestDb, MockServer, String) {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/jwks.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(key.jwk_set()))
        .mount(&mock)
        .await;

    let db = start_db_uninstalled().await;
    let base = spawn(
        &db.pool,
        server::InstallConfig {
            console_url: Some(mock.uri()),
            api_id: Some(api_id),
            ..Default::default()
        },
    )
    .await;
    (db, mock, base)
}

fn body(name: &str, email: &str, password: &str) -> Value {
    json!({ "name": name, "email": email, "password": password })
}

async fn post_setup(base: &str, token: Option<&str>, body: &Value) -> reqwest::Response {
    let mut req = reqwest::Client::new()
        .post(format!("{base}/v1/metadata/setup"))
        .json(body);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    req.send().await.expect("setup request completes")
}

// -- Config / token failures ------------------------------------------------

#[tokio::test]
async fn missing_console_config_returns_503() {
    let db = start_db_uninstalled().await;
    let base = spawn(&db.pool, server::InstallConfig::default()).await;

    let resp = post_setup(&base, None, &body("Admin", "admin@example.com", PASSWORD)).await;
    assert_eq!(resp.status(), 503);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "setup_not_configured");
}

#[tokio::test]
async fn wrong_audience_returns_401() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;

    let token = key.sign("charter-console", &Uuid::new_v4().to_string(), "install");
    let resp = post_setup(
        &base,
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
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;

    let resp = post_setup(&base, None, &body("Admin", "admin@example.com", PASSWORD)).await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn hs256_token_returns_401() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;

    // Forge an HS256 token carrying the right kid/claims — the EdDSA-only
    // allow-list must reject it before any signature check.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "iss": "charter-console",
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
        &base,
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
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let resp = post_setup(
        &base,
        Some(&token),
        &body("Admin", "not-an-email", PASSWORD),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "bad_request");
}

#[tokio::test]
async fn short_password_returns_400() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let resp = post_setup(
        &base,
        Some(&token),
        &body("Admin", "admin@example.com", "short"),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "bad_request");
}

// -- Success + idempotency + gating -----------------------------------------

#[tokio::test]
async fn success_creates_admin_and_opens_registry() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (db, _mock, base) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let resp = post_setup(
        &base,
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
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert!(stamped, "installed_at should be stamped");

    // The admin can sign in with the supplied password (the auth plane is now
    // open).
    let signin = reqwest::Client::new()
        .post(format!("{base}/api/auth/sign-in/email"))
        .json(&json!({ "email": "admin@example.com", "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(signin.status(), 200, "admin should be able to sign in");

    // The returned API token is a working admin bearer credential: the
    // previously-gated registry is now open to it.
    let listing = reqwest::Client::new()
        .get(format!("{base}/v1/metadata/resources"))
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
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);

    let first = post_setup(
        &base,
        Some(&token),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(first.status(), 201);

    let second = post_setup(
        &base,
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
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;
    let token = valid_token(&key, api_id);
    let payload = body("Site Admin", "admin@example.com", PASSWORD);

    // Fire two install requests at once; the advisory lock must serialize them
    // so exactly one wins and the other sees the committed row → 409.
    let (a, b) = tokio::join!(
        post_setup(&base, Some(&token), &payload),
        post_setup(&base, Some(&token), &payload),
    );

    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409], "exactly one install should succeed");
}

#[tokio::test]
async fn auth_and_data_plane_gated_until_setup() {
    let api_id = Uuid::new_v4();
    let key = TestKey::generate();
    let (_db, _mock, base) = spawn_setup(api_id, &key).await;

    // Pre-setup: the auth surface is closed.
    let signup = reqwest::Client::new()
        .post(format!("{base}/api/auth/sign-up/email"))
        .json(&json!({ "name": "Nobody", "email": "nobody@example.com", "password": PASSWORD }))
        .send()
        .await
        .unwrap();
    assert_eq!(signup.status(), 503, "sign-up should be gated pre-setup");
    let doc: Value = signup.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "setup_required");

    // Pre-setup: the data plane is closed too.
    let data = reqwest::Client::new()
        .get(format!("{base}/v1/widgets"))
        .send()
        .await
        .unwrap();
    assert_eq!(data.status(), 503, "data plane should be gated pre-setup");

    // Run setup, then the auth surface opens.
    let token = valid_token(&key, api_id);
    let installed = post_setup(
        &base,
        Some(&token),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(installed.status(), 201);

    let signup_after = reqwest::Client::new()
        .post(format!("{base}/api/auth/sign-up/email"))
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

async fn spawn_setup_token(token: &str) -> (TestDb, String) {
    let db = start_db_uninstalled().await;
    let base = spawn(
        &db.pool,
        server::InstallConfig {
            setup_token: Some(token.to_owned()),
            ..Default::default()
        },
    )
    .await;
    (db, base)
}

#[tokio::test]
async fn setup_token_installs_and_opens_registry() {
    let (_db, base) = spawn_setup_token(SETUP_TOKEN).await;

    let resp = post_setup(
        &base,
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
    let listing = reqwest::Client::new()
        .get(format!("{base}/v1/metadata/resources"))
        .bearer_auth(api_token)
        .send()
        .await
        .unwrap();
    assert_eq!(listing.status(), 200, "registry should be open post-setup");
}

#[tokio::test]
async fn wrong_setup_token_returns_401() {
    let (_db, base) = spawn_setup_token(SETUP_TOKEN).await;

    let resp = post_setup(
        &base,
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
    let (_db, base) = spawn_setup_token(SETUP_TOKEN).await;

    let resp = post_setup(&base, None, &body("Admin", "admin@example.com", PASSWORD)).await;
    assert_eq!(resp.status(), 401);
    let doc: Value = resp.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "invalid_install_token");
}

#[tokio::test]
async fn setup_token_second_call_returns_409() {
    let (_db, base) = spawn_setup_token(SETUP_TOKEN).await;

    let first = post_setup(
        &base,
        Some(SETUP_TOKEN),
        &body("Site Admin", "admin@example.com", PASSWORD),
    )
    .await;
    assert_eq!(first.status(), 201);

    let second = post_setup(
        &base,
        Some(SETUP_TOKEN),
        &body("Other Admin", "other@example.com", PASSWORD),
    )
    .await;
    assert_eq!(second.status(), 409);
    let doc: Value = second.json().await.unwrap();
    assert_eq!(doc["errors"][0]["code"], "already_installed");
}
