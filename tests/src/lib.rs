//! Shared harness for outside-in integration tests. Each `TestApp::spawn()` gives a
//! private Postgres container and a real HTTP server on an ephemeral port, so tests run in
//! parallel without coordination. Prefer one `spawn` per scenario, chaining `step_*` calls,
//! over one per assertion.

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
use db::auth::{
    AdminIdentities, Admins, ApiKeyOwner, ApiKeys, CreateAdmin, CreateApiKey, CreateServiceAccount,
    LinkAdminIdentity, ServiceAccounts, UpdateUser, Users,
};
use oidc::DevIssuer;
use serde_json::{Value, json};
use server::{AdminAuthState, AuthConfig, OAuthProviders, tokens};
use sqlx::postgres::PgPoolOptions;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::postgres::Postgres;
use tokio::net::TcpListener;
use uuid::Uuid;

/// Start a fresh Postgres testcontainer, connect a pool, and apply `modules`' schema.
///
/// Replaces the bootstrap `ledger.rs`, `queue.rs`, `queue_batch.rs`, and
/// `worker_registration.rs` each hand-rolled with drifting `max_connections`.
///
/// `max_connections(8)`: the queue suite's two-worker tests each run
/// `.concurrency(4)`, so two workers plus incidental setup/assertion queries can hold up
/// to 8 connections at once. `ledger.rs`'s single-connection usage just never gets close
/// to the ceiling, so the one value suits both.
///
/// The returned `ContainerAsync` must be held by the caller for as long as the pool is
/// used — once it drops, the container stops and every connection breaks.
pub async fn raw_postgres(modules: &[&[&str]]) -> (Pool, ContainerAsync<Postgres>) {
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
        .max_connections(8)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .expect("connect to test postgres");

    db::ensure_schema(&pool, modules)
        .await
        .expect("apply schema");

    (pool, container)
}

/// Audience the harness's dev issuer mints for, and validates against.
pub const ADMIN_AUDIENCE: &str = "charter-control-plane";

/// Name of the cookie carrying the opaque session token.
///
/// Duplicated from the private constant in `server::services::auth::cookies`, which tests
/// can't reach directly.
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
/// Captured stdout only surfaces on failure, so this turns a panic partway through a long
/// chained scenario into an unambiguous trail of which step broke.
pub fn step(name: &str) {
    println!("--- step: {name} ---");
}

pub struct TestApp {
    pub address: SocketAddr,
    pub base_url: String,
    pub client: reqwest::Client,
    pub pool: Pool,
    pub config: AuthConfig,
    /// The in-process issuer backing this app's control plane, so tests can mint
    /// admin tokens without standing up an IdP.
    dev_issuer: Arc<DevIssuer>,
    _container: ContainerAsync<Postgres>,
    _server: tokio::task::JoinHandle<()>,
}

/// Per-test app options that aren't part of `AuthConfig`. Add new fields (with sensible
/// defaults) rather than introducing new `spawn_*` functions.
#[expect(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct SpawnOptions {
    /// Merges the `/openapi.json`/`/openapi.yaml` routes. Defaults `true`; the
    /// disable-flag test flips it off rather than mutating process env vars (which
    /// would race against other parallel tests).
    pub openapi_enabled: bool,
    /// Merges the `/docs` site. Defaults `true`, mirroring `openapi_enabled`.
    pub docs_enabled: bool,
    /// Merges the `/mcp` tool surface. Defaults `true`.
    pub mcp_enabled: bool,
    /// Forces the `/mcp` mount's strict-protocol narrowing on or off, bypassing
    /// `CHARTER_MCP_STRICT` (which would race other parallel tests). Defaults `false`,
    /// same as the env var being unset. Ignored when `mcp_enabled` is `false`.
    pub mcp_strict: bool,
    /// Data-plane role the `/mcp` read tools act as, bypassing
    /// `CHARTER_MCP_ROLE`. Defaults `None`, same as the env var being unset,
    /// which makes `get_record`/`list_records` refuse.
    pub mcp_role: Option<String>,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            openapi_enabled: true,
            docs_enabled: true,
            mcp_enabled: true,
            mcp_strict: false,
            mcp_role: None,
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
            base_url: base_url.clone(),
            trusted_origins: vec![],
            providers: OAuthProviders::default(),
            password_policy: credentials::PasswordPolicy::default(),
            // Every request the test suite sends arrives from the loopback
            // address the listener bound above, so trust it the way a real
            // deployment would trust its reverse proxy — otherwise every
            // throttle test that fakes distinct IPs via `X-Forwarded-For`
            // would collapse onto a single peer address.
            trusted_proxies: vec![address.ip()],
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
        // The control plane runs on a per-app dev issuer: real JWT validation, real
        // `admins` lookup, ephemeral keys. Same code path production takes, minus the
        // network round trip to an IdP.
        let dev_issuer = Arc::new(DevIssuer::generate(ADMIN_AUDIENCE).expect("dev issuer"));
        let state = server::AppState::from_parts(backends, config.clone()).with_admin_auth(
            AdminAuthState::with_dev_issuer(Arc::clone(&db), Arc::clone(&dev_issuer)),
        );
        // `registry_router` ships separately (mirroring `charter serve`), so merge it on
        // top to restore the `/v1/metadata/*` surface.
        let mut app = server::router(state.clone()).merge(server::registry_router(state.clone()));
        // OpenAPI endpoints sit outside the auth gate, merged the same way `charter serve` does.
        if options.openapi_enabled {
            app = app.merge(server::openapi_router(state.clone()));
        }
        if options.docs_enabled {
            app = app.merge(docs::router(state.db(), "Charter Test".to_owned(), "test"));
        }
        // Pre-gated (`require_admin`), like `registry_router`. Settings are passed
        // explicitly rather than read from `CHARTER_MCP_*` so the mount isn't at the
        // mercy of whatever a developer's shell happens to export.
        if options.mcp_enabled {
            app = app.merge(server::mcp_router_with(
                &state,
                server::McpSettings {
                    strict: options.mcp_strict,
                    role: options.mcp_role.clone(),
                },
            ));
        }
        // Mirrors `charter serve`'s outermost body-limit/security-header/CORS
        // layers, so a test asserting on them exercises the real wiring.
        let app = server::harden(app, &config.trusted_origins);

        let server = tokio::spawn(async move {
            // `with_connect_info` mirrors `charter serve`'s wiring: handlers
            // that throttle on the real peer address (sign-in, token,
            // dev-token) need `ConnectInfo` in the request extensions.
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .expect("axum::serve");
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
            dev_issuer,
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
    /// default `user` role. Returns the authenticated client and the new user's id.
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
    /// `config::Store::import` pair the production `charter import config` CLI uses.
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
                    role: types::Patch::Set(role.to_owned()),
                    ..Default::default()
                },
            )
            .await
            .expect("update user role")
            .expect("user exists");
    }

    /// Create a control-plane operator, mirroring `charter admin create`.
    ///
    /// The row starts unclaimed: no identity is bound until a token bearing a verified
    /// matching email arrives, which is the flow `admin_jwt` then exercises.
    pub async fn seed_admin(&self, email: &str, name: &str) -> Uuid {
        Admins::new(self.db())
            .create(CreateAdmin {
                name: name.to_owned(),
                email: email.to_owned(),
                password_hash: None,
            })
            .await
            .expect("create admin")
            .id
    }

    /// Create an admin that can use the `charter dev` password login.
    ///
    /// Hashes through `server::password` rather than a fixture string, so the test
    /// exercises the same verification the handler performs.
    pub async fn seed_admin_with_password(&self, email: &str, name: &str, password: &str) -> Uuid {
        Admins::new(self.db())
            .create(CreateAdmin {
                name: name.to_owned(),
                email: email.to_owned(),
                password_hash: Some(server::password::hash(password).expect("hash password")),
            })
            .await
            .expect("create admin")
            .id
    }

    /// Bind an IdP identity to an admin, mirroring `charter admin link-identity`.
    pub async fn link_admin_identity(&self, admin_id: Uuid, issuer: &str, subject: &str) {
        AdminIdentities::new(self.db())
            .link(LinkAdminIdentity {
                admin_id,
                issuer: issuer.to_owned(),
                subject: subject.to_owned(),
                email: "linked@example.test".to_owned(),
            })
            .await
            .expect("link admin identity");
    }

    /// Mint a control-plane token for `subject`, asserting a verified `email`.
    ///
    /// Signed by this app's ephemeral key and validated through the same
    /// `oidc::Validator` a production deployment uses — only the key source differs.
    pub fn admin_jwt(&self, subject: &str, email: &str) -> String {
        self.dev_issuer
            .mint(subject, email, "Test Admin", Duration::from_secs(300))
            .expect("mint admin token")
    }

    /// The happy path in one call: create an admin, then mint a token whose first use
    /// claims it. Most control-plane scenarios only need this.
    pub async fn admin_token(&self, email: &str) -> String {
        self.seed_admin(email, "Test Admin").await;
        self.admin_jwt(&format!("subject-{email}"), email)
    }

    /// A client that carries a control-plane bearer token on every request.
    ///
    /// Returns the same `reqwest::Client` type as `signup_with_role`, so call sites driving
    /// `/v1/metadata` don't need to change beyond how the client is obtained.
    pub async fn admin_client(&self) -> reqwest::Client {
        self.admin_client_for(&unique_email("admin")).await
    }

    /// [`Self::admin_client`] for a specific address, when a test needs to name it.
    pub async fn admin_client_for(&self, email: &str) -> reqwest::Client {
        let token = self.admin_token(email).await;
        let mut headers = reqwest::header::HeaderMap::new();
        let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
            .expect("bearer header");
        // Keeps the credential out of `reqwest`'s debug output.
        value.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, value);

        reqwest::Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build admin client")
    }

    /// A token from a *different* ephemeral issuer — correctly formed and correctly
    /// signed, just not by a key this app trusts.
    ///
    /// Not a method: it has nothing to do with this app's own issuer.
    #[must_use]
    pub fn foreign_admin_jwt(email: &str) -> String {
        let other = DevIssuer::generate(ADMIN_AUDIENCE).expect("second dev issuer");
        other
            .mint("intruder", email, "Intruder", Duration::from_secs(300))
            .expect("mint")
    }

    /// Create a service account, mirroring what `charter service-account create` does.
    ///
    /// No HTTP route mints machine identities, so tests seed this straight into the
    /// database the same way `set_role` does.
    pub async fn create_service_account(&self, name: &str, role: &str) -> Uuid {
        ServiceAccounts::new(self.db())
            .create(CreateServiceAccount {
                name: name.to_owned(),
                description: None,
                role: role.to_owned(),
            })
            .await
            .expect("create service account")
            .id
    }

    /// Mint a key owned by `account_id` and return the plaintext bearer token.
    ///
    /// Hashes through `server::tokens` rather than reimplementing SHA-256 here, so the
    /// test can't pass against a hash format the server no longer uses.
    pub async fn service_account_key(&self, account_id: Uuid) -> String {
        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        ApiKeys::new(self.db())
            .create(CreateApiKey {
                owner: ApiKeyOwner::ServiceAccount(account_id),
                name: Some("test key".to_owned()),
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: None,
            })
            .await
            .expect("create service-account key");
        plaintext
    }

    /// Flip a service account's `disabled` flag.
    pub async fn set_service_account_disabled(&self, account_id: Uuid, disabled: bool) {
        ServiceAccounts::new(self.db())
            .set_disabled(account_id, disabled)
            .await
            .expect("set service account disabled");
    }

    /// Register a resource whose read permission is filtered to "rows owned by the
    /// caller", and seed exactly one row owned by `owner_id`.
    ///
    /// `claim` selects which identity the filter resolves against (`id` for the acting
    /// user, `service_account_id` for a machine identity), so a test can check that
    /// scoping from the outside.
    pub async fn register_owner_scoped_resource(
        &self,
        name: &str,
        role: &str,
        claim: &str,
        owner_id: Uuid,
    ) -> Uuid {
        let db = self.db();

        let resource = db::Resources::new(Arc::clone(&db))
            .create(db::CreateResource {
                name: name.to_owned(),
                enabled: Some(true),
                allow_anonymous_access: Some(false),
                ..Default::default()
            })
            .await
            .expect("create resource");

        db::Manager::new(self.pool.clone())
            .ensure_table(name)
            .await
            .expect("create data table");

        db::Fields::new(Arc::clone(&db))
            .create(db::CreateField {
                resource_id: resource.id,
                name: "owner_id".to_owned(),
                field_type: "string".to_owned(),
                ..Default::default()
            })
            .await
            .expect("create owner_id field");

        // `read` and `delete` both carry the filter, so callers can assert
        // ownership scoping through whichever of index/show/delete suits the
        // scenario — all three enforce `ctx.filters` the same way.
        let permissions = db::Permissions::new(Arc::clone(&db));
        for action in ["read", "delete"] {
            permissions
                .create(db::CreatePermission {
                    resource_id: resource.id,
                    role: role.to_owned(),
                    action: action.to_owned(),
                    fields: json!(["owner_id"]),
                    filters: Some(json!([{
                        "field": "owner_id", "operator": "eq", "claim": claim
                    }])),
                    checks: None,
                })
                .await
                .expect("create permission");
        }

        // Seeded directly rather than over HTTP: the point of the test is the
        // filter, and writing through the API would itself be subject to it.
        let table = db::safe_table_name(name);
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "INSERT INTO \"{table}\" (data) \
             VALUES (jsonb_build_object('owner_id', $1::text)) RETURNING id"
        )))
        .bind(owner_id.to_string())
        .fetch_one(&self.pool)
        .await
        .expect("seed row")
    }

    /// Hand-sign a `Cookie:` header for `token`, bypassing the sign-in handler entirely —
    /// `token` need not correspond to a real `sessions` row. Use this only to prove the DB
    /// lookup (not just the signature check) gates access; otherwise prefer `signup`.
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

    /// Decrypt a `PrivateCookieJar` cookie using the app's own signing key,
    /// so tests can assert on what's actually inside without the server
    /// exposing its internal cookie types. `raw_set_cookie` is a full
    /// `Set-Cookie` header value (e.g. `charter_oauth_state=...; Path=/; ...`).
    pub fn decrypt_private_cookie(&self, raw_set_cookie: &str) -> String {
        let key = Key::from(self.config.cookie_signing_key.as_slice());
        // The base64 an encrypted value carries includes `/` and `+`, which
        // axum-extra percent-encodes on the wire — `parse_encoded` undoes
        // that, unlike plain `parse`.
        let cookie =
            Cookie::parse_encoded(raw_set_cookie.to_owned()).expect("parse Set-Cookie header");
        let name = cookie.name().to_owned();
        let mut jar = CookieJar::new();
        jar.add_original(cookie);
        jar.private_mut(&key)
            .get(&name)
            .expect("cookie decrypts with the app's key")
            .value()
            .to_owned()
    }
}

/// One client per common `examples/homes.yaml` role.
///
/// Plus the ids permission checks and ownership fields key off of: an
/// anonymous client, a `user`, and an `agent` (the only role the fixture
/// lets create `properties`).
pub struct Roles {
    pub public: reqwest::Client,
    pub user: reqwest::Client,
    pub user_id: Uuid,
    pub agent: reqwest::Client,
    pub agent_id: Uuid,
}

/// Sign up a `user`-role client and an `agent`-role client.
///
/// `app` must already carry the homes registry (i.e. be spawned via
/// [`TestApp::spawn_with_homes_registry`]) — the opening move
/// `homes_registry.rs`, `include.rs`, and `import_endpoint.rs` each hand-rolled.
pub async fn signup_homes_roles(app: &TestApp) -> Roles {
    let (user, user_id) = app
        .signup_with_role(
            "Regular User",
            &unique_email("user"),
            "correct-horse-battery-staple",
            None,
        )
        .await;

    let (agent, agent_id) = app
        .signup_with_role(
            "Agent Smith",
            &unique_email("agent"),
            "correct-horse-battery-staple",
            Some("agent"),
        )
        .await;

    Roles {
        public: reqwest::Client::new(),
        user,
        user_id,
        agent,
        agent_id,
    }
}

/// POST a `properties` row as `roles.agent`, merging `overrides` onto the
/// fixture's ~10-field base attribute set, and return the new row's id.
pub async fn create_property_with(app: &TestApp, roles: &Roles, overrides: Value) -> Uuid {
    let mut attributes = json!({
        "title": "Sunny 3BR",
        "price": 750_000,
        "bedrooms": 3,
        "bathrooms": 2,
        "property_type": "house",
        "status": "active",
        "address": "123 Main St",
        "city": "Austin",
        "state": "TX",
        "zip_code": "78701",
        "listed_by": roles.agent_id.to_string(),
    });
    if let (Value::Object(base), Value::Object(over)) = (&mut attributes, &overrides) {
        for (k, v) in over {
            base.insert(k.clone(), v.clone());
        }
    }
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": attributes,
            }
        }))
        .send()
        .await
        .expect("agent create property");
    assert_eq!(
        response.status(),
        201,
        "agent should be able to create properties: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("create-property json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("response carries property id")
}

/// Assert a response is a spec-compliant JSON:API error envelope
/// (<https://jsonapi.org/format/#errors>) and return the parsed body.
pub async fn assert_json_api_error(response: reqwest::Response, expected_status: u16) -> Value {
    assert_eq!(
        response.status().as_u16(),
        expected_status,
        "unexpected HTTP status",
    );
    let ct = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body: Value = response.json().await.expect("json body");
    assert!(
        ct.starts_with("application/vnd.api+json"),
        "Content-Type must be vnd.api+json, got {ct:?} body={body}"
    );
    assert!(
        body.get("data").is_none(),
        "JSON:API error doc must not include `data`: {body}"
    );
    let errors = body["errors"]
        .as_array()
        .unwrap_or_else(|| panic!("`errors` must be an array: {body}"));
    assert!(!errors.is_empty(), "errors array must not be empty: {body}");
    let status_str = expected_status.to_string();
    for err in errors {
        assert_eq!(
            err["status"].as_str(),
            Some(status_str.as_str()),
            "error.status mirrors HTTP status: {err}"
        );
        assert!(
            err["title"].is_string(),
            "error.title must be a string: {err}"
        );
        assert!(
            err["code"].is_string(),
            "error.code must be a string: {err}"
        );
        if let Some(source) = err.get("source") {
            if let Some(pointer) = source.get("pointer").and_then(Value::as_str) {
                assert!(
                    pointer.is_empty() || pointer.starts_with('/'),
                    "source.pointer must be an RFC 6901 JSON Pointer (got {pointer:?})"
                );
            }
        }
    }
    body
}
