//! Handler-facing application state: the infrastructure backends later
//! subsystems build on ([`db::Database`] port, native [`Pool`], [`Ledger`] and
//! [`Queue`]) plus the [`AuthState`] auth-dependency bundle used by the
//! authentication middleware.
//!
//! Per D3 these are plain fields — no DI container. The composition root either
//! hands over a [`Backends`] bundle it assembled, or a bare `db::Pool` from
//! which the extra ports are derived.

use std::sync::Arc;

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use db::{Database, Ledger, Pool};
use queue::Queue;

use crate::services::auth::{AuthConfig, AuthState};
use crate::services::install::{InstallConfig, InstallService};

/// The infrastructure ports the application is built on, mirroring
/// `crates/api/src/state.rs`'s `Backends`.
///
/// The composition root chooses the concrete backends and hands them to
/// [`AppState::from_backends`]. Bare-pool constructors ([`AppState::new`],
/// [`AppState::from_url`], [`AppState::connect`]) derive these from a single
/// `db::Pool` instead.
pub struct Backends {
    /// Backend-agnostic record/registry data port (handlers/middleware).
    pub db: Arc<dyn Database>,
    /// Native sqlx pool, for the typed `db::auth::*` repositories and the parts
    /// not yet on the `Database` port.
    pub pool: Pool,
    /// Audit-trail port.
    pub ledger: Arc<dyn Ledger>,
    /// Background-job port (CSV import dispatch, later stories).
    pub queue: Arc<dyn Queue>,
    /// Telemetry port. `otel::noop()` when the composition root hasn't wired
    /// a real backend in.
    pub telemetry: otel::Handle,
}

/// Shared state handed to axum handlers/middleware via `State<AppState>`.
#[derive(Clone)]
pub struct AppState {
    db: Arc<dyn Database>,
    pool: Pool,
    ledger: Arc<dyn Ledger>,
    queue: Arc<dyn Queue>,
    auth: AuthState,
    /// Install-verification config behind `POST /v1/metadata/setup`. The
    /// `require_setup` gate reads the `setup` *table* (via [`AppState::pool`]),
    /// not this — this is only the credential-verification config the installer
    /// consumes. (The admin role lives on the auth config, reachable via
    /// `state.auth().config().admin_role`.)
    install_config: InstallConfig,
    /// Telemetry port, threaded into the handlers/middleware/services that
    /// enrich spans and record metrics. Defaults to `otel::noop()` so no
    /// existing bare-pool constructor breaks.
    telemetry: otel::Handle,
}

impl AppState {
    /// Construct from a raw `db::Pool` — used for test injection and by the
    /// bare-pool composition path. The extra ports (`db`/`ledger`/`queue`) are
    /// derived from the pool; the auth cookie key comes from the environment
    /// ([`AuthConfig::from_env`]), falling back to the deterministic dev key.
    /// Telemetry defaults to [`otel::noop()`] — use [`AppState::with_telemetry`]
    /// to attach a real handle.
    pub fn new(pool: Pool) -> Self {
        Self::from_pool(pool, AuthConfig::from_env(), InstallConfig::from_env())
    }

    /// Construct with an explicit cookie signing key — used by auth tests that
    /// need to mint session cookies signed with a key they control. The rest of
    /// the config comes from the environment (dev-safe defaults).
    pub fn with_cookie_key(pool: Pool, cookie_signing_key: &[u8]) -> Self {
        let mut config = AuthConfig::from_env();
        config.cookie_signing_key = cookie_signing_key.to_vec();
        Self::from_pool(pool, config, InstallConfig::from_env())
    }

    /// Construct with a fully-specified [`AuthConfig`] — used by the OAuth
    /// integration tests, which must point the provider endpoints at a mock
    /// server and set the public `base_url` to the bound test address. Ports
    /// (`db`/`ledger`/`queue`) are derived from the pool.
    pub fn with_auth_config(pool: Pool, config: AuthConfig) -> Self {
        Self::from_pool(pool, config, InstallConfig::from_env())
    }

    /// Construct with an explicit [`InstallConfig`] — used by the setup/install
    /// integration tests, which point the console flow at a wiremock JWKS
    /// listener or configure a static setup token. The auth cookie key comes
    /// from the environment.
    pub fn with_install_config(pool: Pool, install: InstallConfig) -> Self {
        Self::from_pool(pool, AuthConfig::from_env(), install)
    }

    /// Construct from an explicit [`Backends`] bundle plus a fully-specified
    /// [`AuthConfig`] and [`InstallConfig`]. This is the composition path the
    /// integration-test harness needs: it must pin `base_url`/`providers`/the
    /// cookie key (auth config) *and* inject the console setup config (install)
    /// at once, which no single-config constructor covers. Mirrors
    /// `api::AppState::new(backends, auth_config, install)`.
    pub fn from_parts(backends: Backends, auth_config: AuthConfig, install: InstallConfig) -> Self {
        let Backends {
            db,
            pool,
            ledger,
            queue,
            telemetry,
        } = backends;
        let auth = AuthState::new(pool.clone(), auth_config);
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            install_config: install,
            telemetry,
        }
    }

    /// Construct from an explicit [`Backends`] bundle assembled by the
    /// composition root. The auth + install config are derived from the
    /// environment.
    pub fn from_backends(backends: Backends) -> Self {
        let Backends {
            db,
            pool,
            ledger,
            queue,
            telemetry,
        } = backends;
        let auth = AuthState::new(pool.clone(), AuthConfig::from_env());
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            install_config: InstallConfig::from_env(),
            telemetry,
        }
    }

    /// Build from a bare pool with a no-op telemetry handle. Every bare-pool
    /// constructor (`new`, `with_cookie_key`, `with_auth_config`,
    /// `with_install_config`) goes through this so existing test call sites
    /// keep working unchanged; callers that want real telemetry chain
    /// [`AppState::with_telemetry`] afterward.
    fn from_pool(pool: Pool, config: AuthConfig, install_config: InstallConfig) -> Self {
        let telemetry = otel::noop();
        let db: Arc<dyn Database> =
            Arc::new(db::Postgres::new(pool.clone()).with_telemetry(Arc::clone(&telemetry)));
        let ledger: Arc<dyn Ledger> = Arc::new(ledger::PostgresLedger::new(pool.clone()));
        let queue: Arc<dyn Queue> = Arc::new(queue::PostgresQueue::new(pool.clone()));
        let auth = AuthState::new(pool.clone(), config);
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            install_config,
            telemetry,
        }
    }

    /// Construct from an explicit connection URL — what `charter serve` passes
    /// after reading `DATABASE_URL`.
    pub async fn from_url(url: &str) -> db::DatabaseResult<Self> {
        let pg = db::Postgres::from_url(url).await?;
        Ok(Self::from_pool(
            pg.pool().clone(),
            AuthConfig::from_env(),
            InstallConfig::from_env(),
        ))
    }

    /// Construct from explicit [`db::ConnectOptions`], for callers that need to
    /// size the pool.
    pub async fn connect(options: &db::ConnectOptions) -> db::DatabaseResult<Self> {
        let pg = db::Postgres::connect(options).await?;
        Ok(Self::from_pool(
            pg.pool().clone(),
            AuthConfig::from_env(),
            InstallConfig::from_env(),
        ))
    }

    /// Accessor used by handlers/middleware to reach the database port.
    pub fn db(&self) -> Arc<dyn Database> {
        Arc::clone(&self.db)
    }

    /// The native sqlx pool, for the typed auth repositories and the parts not
    /// yet on the `Database` port.
    pub fn pool(&self) -> Pool {
        self.pool.clone()
    }

    /// The audit-trail port.
    pub fn ledger(&self) -> Arc<dyn Ledger> {
        Arc::clone(&self.ledger)
    }

    /// The background-job port.
    pub fn queue(&self) -> Arc<dyn Queue> {
        Arc::clone(&self.queue)
    }

    /// The telemetry port, threaded into handlers/middleware/services that
    /// enrich spans and record metrics.
    #[must_use]
    pub fn telemetry(&self) -> otel::Handle {
        Arc::clone(&self.telemetry)
    }

    /// Attach a telemetry handle, replacing the default no-op one.
    ///
    /// Rebuilds the `db` port over the existing native pool with
    /// `telemetry` attached (via [`db::Postgres::with_telemetry`]) so the
    /// `Database` port chokepoint (`insert`/`get`/`list`/... ) emits `db.*`
    /// spans and `charter.db.*` metrics too — not just the handlers and HTTP
    /// middleware. This assumes the bare-pool-derived `Postgres` backend;
    /// callers that supplied a custom `db` via [`Backends`] should set its
    /// telemetry at construction time instead (`Backends.telemetry`) rather
    /// than relying on this rebuild.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: otel::Handle) -> Self {
        self.db =
            Arc::new(db::Postgres::new(self.pool.clone()).with_telemetry(Arc::clone(&telemetry)));
        self.telemetry = telemetry;
        self
    }

    /// Accessor used by the authentication middleware to reach the auth
    /// dependency bundle (repositories, cookie key, verification cache).
    pub(crate) const fn auth(&self) -> &AuthState {
        &self.auth
    }

    /// The outbound webhook fan-out service (built on demand from the shared
    /// `db`/`queue` ports).
    pub(crate) fn webhooks(&self) -> crate::services::webhook::WebhookService {
        crate::services::webhook::WebhookService::new(self.db(), self.queue(), self.telemetry())
    }

    /// The dynamic record data-plane service (`state.records()`). Built on
    /// demand from the shared ports; the constructed repositories are cheap
    /// handles over the `Arc<dyn Database>` port.
    pub(crate) fn records(&self) -> crate::services::resource::ResourceService {
        crate::services::resource::ResourceService::new(
            self.db(),
            self.ledger(),
            self.queue(),
            self.webhooks(),
        )
    }

    /// The one-shot install service behind `POST /v1/metadata/setup`. Composes
    /// the auth repositories (users/accounts/api-keys via the [`AuthState`]
    /// bundle), the native pool (setup-table store), and the [`InstallConfig`].
    pub(crate) fn installer(&self) -> InstallService {
        InstallService::new(
            self.auth.clone(),
            self.pool.clone(),
            self.install_config.clone(),
        )
    }
}

// Lets `SignedCookieJar` resolve its signing `Key` under `AppState` — used by
// the `Principal` extractor and every `/api/auth/*` handler that takes a jar.
impl FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.auth().cookie_key()
    }
}

// Lets the merged read-only `ledger` routes extract `State<Pool>` — the native
// sqlx pool their handlers are built on (`kernel::Pool == db::Pool`).
impl FromRef<AppState> for Pool {
    fn from_ref(state: &AppState) -> Self {
        state.pool()
    }
}

// Lets the otel HTTP-instrumentation middleware (`otel::instrument`) extract
// `State<otel::Handle>` under `AppState`.
impl FromRef<AppState> for otel::Handle {
    fn from_ref(state: &AppState) -> Self {
        state.telemetry()
    }
}
