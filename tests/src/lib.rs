//! Shared harness for outside-in integration tests. One `TestApp::spawn()` per
//! test gives a private Postgres container + a real HTTP server on an ephemeral
//! port, so tests can run in parallel without coordination.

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
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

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

pub struct TestApp {
    pub address: SocketAddr,
    pub base_url: String,
    pub client: reqwest::Client,
    pub pool: Pool,
    pub config: AuthConfig,
    _container: ContainerAsync<Postgres>,
    _server: tokio::task::JoinHandle<()>,
}

/// Per-test app options that aren't part of `AuthConfig`. Add new fields
/// (with sensible defaults) rather than introducing new `spawn_*` functions.
#[derive(Debug, Clone)]
pub struct SpawnOptions {
    /// Merges the `server` crate's `/openapi.json` and `/openapi.yaml` routes.
    /// Default: `true` so most tests don't need to opt in; the disable-flag
    /// test flips this off so it doesn't have to mutate process env vars
    /// (which would race against other parallel tests).
    pub openapi_enabled: bool,
    /// Stamps the `setup` table as installed so the `require_setup` gate (which
    /// probes the table on every request) lets routes through. Default: `true`
    /// so existing tests (which never call `/setup`) keep their open registry.
    /// The setup-endpoint tests flip this to `false` to exercise the install
    /// flow from scratch.
    pub setup_initially_ready: bool,
    /// Console-verification config for the `/v1/metadata/setup` endpoint.
    /// Default: empty (endpoint returns 503 `setup_not_configured`). The setup
    /// tests inject a `console_url` pointing at a wiremock JWKS server.
    pub install_config: server::InstallConfig,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            openapi_enabled: true,
            setup_initially_ready: true,
            install_config: server::InstallConfig::default(),
        }
    }
}

impl TestApp {
    pub async fn spawn() -> Self {
        Self::spawn_with(|_| {}).await
    }

    /// Spawn with a closure that mutates the `AuthConfig` before the server
    /// starts. Used by OAuth tests to inject `providers` whose URLs point at
    /// a `wiremock::MockServer`, and by future tests that need a custom TTL,
    /// secure-cookie flag, etc.
    pub async fn spawn_with<F: FnOnce(&mut AuthConfig)>(mutate: F) -> Self {
        Self::spawn_full(mutate, SpawnOptions::default()).await
    }

    /// Spawn with both an `AuthConfig` mutator and explicit `SpawnOptions`.
    /// Use this when a test needs to toggle a router-level flag (e.g. the
    /// `OpenAPI` endpoints) without poisoning process env for other parallel
    /// tests.
    pub async fn spawn_opts(options: SpawnOptions) -> Self {
        Self::spawn_full(|_| {}, options).await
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

        // Stamp the `setup` table as installed so the `require_setup` gate opens
        // for tests that don't drive the real install flow. `installed_by` is
        // nullable, so no user row is required.
        if options.setup_initially_ready {
            sqlx::query(
                "INSERT INTO setup (started_at, installed_at) VALUES (CURRENT_DATE, CURRENT_DATE)",
            )
            .execute(&pool)
            .await
            .expect("seed setup as installed");
        }

        // Bind first so the harness's `base_url` matches the OAuth provider's
        // `callbackURL` allow-list (`base_url` is always trusted).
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

        // Same storage-port wiring as `charter serve`: the API works against
        // the `Database`/`Ledger`/`Queue` traits, backed here by the
        // per-test Postgres container.
        let db: Arc<dyn db::Database> = Arc::new(db::Postgres::new(pool.clone()));
        let app_ledger = Arc::new(db::PostgresLedger::new(pool.clone()));
        let queue = Arc::new(queue::PostgresQueue::new(pool.clone()));
        let backends = server::Backends {
            db: Arc::clone(&db),
            pool: pool.clone(),
            ledger: app_ledger,
            queue,
            // The frozen suite asserts HTTP behavior, not telemetry — a no-op
            // handle keeps every instrumented call site inert here. The
            // telemetry-specific assertions live in
            // `crates/server/tests/telemetry.rs`, which injects a recorder.
            telemetry: otel::noop(),
        };
        let state =
            server::AppState::from_parts(backends, config.clone(), options.install_config.clone());
        // `server::router` is the gated core: the `/v1/{resource}` data plane +
        // `/api/auth/*` (behind `require_setup`), the ungated `/v1/metadata/setup`
        // install endpoint, the admin-gated read-only `ledger` plane, and the
        // ungated `/healthz`/`/readyz` probes. The registry CRUD ships as a
        // separate, pre-gated `registry_router` (mirroring how `charter serve`
        // mounts it), so merge it on top to restore the `/v1/metadata/*` surface.
        let mut app = server::router(state.clone()).merge(server::registry_router(state.clone()));
        // The `OpenAPI` endpoints sit outside the auth/setup gates and are merged
        // alongside the core router, the same way `charter serve` mounts them.
        if options.openapi_enabled {
            app = app.merge(server::openapi_router(state));
        }

        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("axum::serve");
        });

        let client = reqwest::Client::builder()
            .cookie_store(true)
            // Capture redirects ourselves so OAuth tests can inspect Location.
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

    /// A `Database` port over this app's pool, for tests that drive the
    /// registry stores (`Resources`, `Permissions`, `Fields`, …) directly.
    pub fn db(&self) -> Arc<dyn db::Database> {
        Arc::new(db::Postgres::new(self.pool.clone()))
    }

    /// A fresh `reqwest` client that keeps cookies (so a session set by
    /// `signup`/`signup_with_role` sticks) and surfaces redirects instead of
    /// following them. Each role in a test wants its own client so their
    /// sessions don't bleed together.
    pub fn cookie_client() -> reqwest::Client {
        reqwest::Client::builder()
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build cookie client")
    }

    /// Spin up a brand-new cookie client, sign a user up on it, and — when
    /// `role` is `Some` — promote them past the default `user` role. Returns
    /// the authenticated client alongside the new user's id.
    ///
    /// This folds the `cookie_client` + `signup` + `set_role` dance that every
    /// role-matrix test repeats into one call. Pass `None` to keep the default
    /// `user` role; pass `Some("agent")`/`Some("admin")`/… to elevate.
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

    /// Parse a registry YAML file and apply it to this app's database using
    /// the exact `config::from_path` + `config::import` pair the production
    /// `charter import` CLI uses (`src/import.rs`).
    pub async fn import_registry(&self, yaml_path: &Path) {
        let cfg = config::from_path(yaml_path).expect("parse registry yaml");
        config::import(&self.pool, &cfg)
            .await
            .expect("import registry");
    }

    /// POST `/api/auth/sign-up/email` on the given client and return the new
    /// user's id. Cookies are stored on the client (assuming `cookie_store`
    /// is enabled), so subsequent requests on it are authenticated.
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

    /// Promote a user to a non-default role. Signup always assigns the
    /// `default_role` ("user"); higher-privilege roles like `agent` only
    /// exist by direct DB update.
    pub async fn set_role(&self, user_id: Uuid, role: &str) {
        Users::new(self.pool.clone())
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
}
