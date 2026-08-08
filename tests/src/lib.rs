//! Shared harness for outside-in integration tests. Each `TestApp::spawn()` gives a
//! private Postgres container + a real HTTP server on an ephemeral port, so tests run in
//! parallel without coordination.
//!
//! Prefer one `spawn` per *scenario*, not per assertion. `cargo nextest` runs every
//! `#[test]` in its own process, so a shared `static` app would start a container per test
//! anyway — the way to amortize startup is a single `#[tokio::test]` whose body is an
//! ordered list of `step_*` calls chained on the state the previous step left behind.
//! Scenarios that share a container must scope their assertions accordingly: prefer
//! id-scoped or before/after-delta counts over absolute `SELECT COUNT(*)` totals.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cookie::{Cookie, CookieJar, Key};
use db::Pool;
use db::auth::{UpdateUser, Users};
use serde_json::{Value, json};
use server::{AuthConfig, OAuthProviders};
use sqlx::postgres::PgPoolOptions;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::postgres::Postgres;
use tokio::net::TcpListener;
use uuid::Uuid;

/// Name of the cookie carrying the opaque session token.
///
/// Matches the private `SESSION_COOKIE_NAME` in `server::services::auth::cookies`,
/// duplicated here since tests build raw `Cookie:` headers and can't reach that constant.
pub const SESSION_COOKIE_NAME: &str = "charter_auth_session_token";

/// Absolute path to `examples/homes.yaml`, the registry fixture the `/v1/*` scenarios import.
///
/// `CARGO_MANIFEST_DIR` is `<repo>/tests` for every test binary in this crate, so
/// `../examples` resolves the same way regardless of which file asks.
#[must_use]
pub fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

/// A `{prefix}-{uuid}@example.test` address.
///
/// Chained scenarios sign up repeatedly against one long-lived app, so every signup needs
/// an address that can't collide with an earlier step's on the `users` unique constraint.
#[must_use]
pub fn unique_email(prefix: &str) -> String {
    format!("{prefix}-{}@example.test", Uuid::new_v4())
}

/// Print a marker naming the step about to run.
///
/// `cargo nextest` only surfaces captured stdout when a test fails, so this turns a panic
/// partway through a long chained scenario into an unambiguous "steps 1..n passed, n+1 is
/// where it broke" trail.
pub fn step(name: &str) {
    println!("--- step: {name} ---");
}

pub struct TestApp {
    pub address: SocketAddr,
    pub base_url: String,
    pub client: reqwest::Client,
    pub pool: Pool,
    pub config: AuthConfig,
    _container: ContainerAsync<Postgres>,
    _server: tokio::task::JoinHandle<()>,
}

/// Per-test app options that aren't part of `AuthConfig`. Add new fields (with sensible
/// defaults) rather than introducing new `spawn_*` functions.
#[derive(Debug, Clone)]
pub struct SpawnOptions {
    /// Merges the `/openapi.json`/`/openapi.yaml` routes. Defaults `true`; the
    /// disable-flag test flips it off rather than mutating process env vars (which
    /// would race against other parallel tests).
    pub openapi_enabled: bool,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            openapi_enabled: true,
        }
    }
}

impl TestApp {
    pub async fn spawn() -> Self {
        Self::spawn_with(|_| {}).await
    }

    /// Spawn with a closure that mutates the `AuthConfig` before the server starts. Used
    /// by OAuth tests to inject `providers` pointing at a `wiremock::MockServer`.
    pub async fn spawn_with<F: FnOnce(&mut AuthConfig)>(mutate: F) -> Self {
        Self::spawn_full(mutate, SpawnOptions::default()).await
    }

    /// Spawn with both an `AuthConfig` mutator and explicit `SpawnOptions`, for tests
    /// that need to toggle a router-level flag without poisoning process env.
    pub async fn spawn_opts(options: SpawnOptions) -> Self {
        Self::spawn_full(|_| {}, options).await
    }

    /// `spawn()` plus `import_registry(&homes_yaml_path())` — the opening move of every
    /// scenario that drives the `/v1/*` resource surface.
    pub async fn spawn_with_homes_registry() -> Self {
        let app = Self::spawn().await;
        app.import_registry(&homes_yaml_path()).await;
        app
    }

    /// Like `spawn_with_homes_registry`, but applies `options` first, for scenarios that
    /// also need a router-level flag toggled.
    pub async fn spawn_opts_with_homes_registry(options: SpawnOptions) -> Self {
        let app = Self::spawn_opts(options).await;
        app.import_registry(&homes_yaml_path()).await;
        app
    }

    async fn spawn_full<F: FnOnce(&mut AuthConfig)>(mutate: F, options: SpawnOptions) -> Self {
        let container = Postgres::default()
            .with_tag("17-alpine")
            .start()
            .await
            .expect("start postgres container");

        let host = container.get_host().await.expect("container host");
        let port = container
            .get_host_port_ipv4(5432)
            .await
            .expect("container port");
        let url = format!("postgres://postgres:postgres@{host}:{port}/postgres");

        let pool = PgPoolOptions::new()
            .max_connections(5)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&url)
            .await
            .expect("connect to test postgres");

        db::ensure_schema(&pool, &[ledger::STATEMENTS])
            .await
            .expect("apply schema");

        // Bind first so `base_url` matches the OAuth provider's `callbackURL` allow-list.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let address = listener.local_addr().expect("local_addr");
        let base_url = format!("http://{address}");

        let mut config = AuthConfig {
            cookie_signing_key: vec![0xAB; 64],
            session_ttl: Duration::from_secs(60 * 60),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            admin_role: "admin".into(),
            base_url: base_url.clone(),
            trusted_origins: vec![],
            providers: OAuthProviders::default(),
            password_policy: credentials::PasswordPolicy::default(),
        };
        mutate(&mut config);

        // Same storage-port wiring as `charter serve`, backed here by the per-test
        // Postgres container.
        let db: Arc<dyn db::Database> = Arc::new(db::Postgres::new(pool.clone()));
        let app_ledger = Arc::new(db::PostgresLedger::new(pool.clone()));
        let queue = Arc::new(queue::PostgresQueue::new(pool.clone()));
        let backends = server::Backends {
            db: Arc::clone(&db),
            pool: pool.clone(),
            ledger: app_ledger,
            queue,
            // This suite asserts HTTP behavior, not telemetry — a no-op handle keeps
            // instrumented call sites inert. Telemetry assertions live in
            // `crates/server/tests/telemetry.rs`, which injects a recorder.
            telemetry: otel::noop(),
        };
        let state = server::AppState::from_parts(backends, config.clone());
        // `registry_router` ships separately (mirroring `charter serve`), so merge it on
        // top to restore the `/v1/metadata/*` surface.
        let mut app = server::router(state.clone()).merge(server::registry_router(state.clone()));
        // OpenAPI endpoints sit outside the auth gate, merged the same way `charter serve` does.
        if options.openapi_enabled {
            app = app.merge(server::openapi_router(state));
        }

        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("axum::serve");
        });

        let client = reqwest::Client::builder()
            .cookie_store(true)
            // Capture redirects so OAuth tests can inspect Location.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build reqwest client");

        Self {
            base_url,
            address,
            client,
            pool,
            config,
            _container: container,
            _server: server,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// A `Database` port over this app's pool, for tests that drive the registry stores
    /// directly.
    pub fn db(&self) -> Arc<dyn db::Database> {
        Arc::new(db::Postgres::new(self.pool.clone()))
    }

    /// A fresh `reqwest` client that keeps cookies (so a session set by `signup` sticks)
    /// and surfaces redirects instead of following them. Each role wants its own client
    /// so sessions don't bleed together.
    pub fn cookie_client() -> reqwest::Client {
        reqwest::Client::builder()
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build cookie client")
    }

    /// Spin up a cookie client, sign a user up, and optionally promote them past the
    /// default `user` role. Returns the authenticated client and the new user's id —
    /// folds the `cookie_client` + `signup` + `set_role` dance role-matrix tests repeat.
    pub async fn signup_with_role(
        &self,
        name: &str,
        email: &str,
        password: &str,
        role: Option<&str>,
    ) -> (reqwest::Client, Uuid) {
        let client = Self::cookie_client();
        let id = self.signup(&client, name, email, password).await;
        if let Some(role) = role {
            self.set_role(id, role).await;
        }
        (client, id)
    }

    /// Parse a registry YAML file and apply it using the same `config::from_path` +
    /// `config::Store::import` pair the production `charter import` CLI uses.
    pub async fn import_registry(&self, yaml_path: &Path) {
        let cfg = config::from_path(yaml_path).expect("parse registry yaml");
        config::Store::new(self.pool.clone())
            .import(&cfg)
            .await
            .expect("import registry");
    }

    /// POST `/api/auth/sign-up/email` on the given client and return the new user's id.
    /// Cookies are stored on the client, so subsequent requests on it are authenticated.
    pub async fn signup(
        &self,
        client: &reqwest::Client,
        name: &str,
        email: &str,
        password: &str,
    ) -> Uuid {
        let response = client
            .post(self.url("/api/auth/sign-up/email"))
            .json(&json!({ "name": name, "email": email, "password": password }))
            .send()
            .await
            .expect("signup request completes");
        assert_eq!(response.status(), 200, "signup should succeed for {email}");
        let body: Value = response.json().await.expect("signup json");
        body["data"]["id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .expect("signup response carries user id")
    }

    /// Promote a user to a non-default role. Signup always assigns `default_role`
    /// ("user"); higher-privilege roles like `agent` only exist by direct DB update.
    pub async fn set_role(&self, user_id: Uuid, role: &str) {
        Users::new(self.db())
            .update(
                user_id,
                UpdateUser {
                    role: Some(Some(role.to_owned())),
                    ..Default::default()
                },
            )
            .await
            .expect("update user role")
            .expect("user exists");
    }

    /// Hand-sign a `Cookie:` header for `token`, bypassing the sign-in handler entirely —
    /// `token` need not correspond to a real `sessions` row. Reach for this only to prove
    /// the DB lookup (not just the signature check) gates access; otherwise prefer
    /// `signup`/`signup_with_role`, which exercise the real issuance path.
    pub fn signed_session_cookie(&self, token: &str) -> String {
        let key = Key::from(self.config.cookie_signing_key.as_slice());
        let mut jar = CookieJar::new();
        jar.signed_mut(&key)
            .add(Cookie::new(SESSION_COOKIE_NAME, token.to_owned()));
        let value = jar
            .get(SESSION_COOKIE_NAME)
            .expect("signed cookie present")
            .value()
            .to_owned();
        format!("{SESSION_COOKIE_NAME}={value}")
    }
}
