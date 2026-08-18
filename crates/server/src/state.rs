//! Handler-facing application state: the infrastructure backends later
//! subsystems build on ([`db::Database`] port, native [`Pool`], [`Ledger`] and
//! [`Queue`]) plus the [`AuthState`] auth-dependency bundle used by the
//! authentication middleware.

use std::sync::Arc;

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use db::{Database, Ledger, Pool};
use queue::Queue;

use crate::middleware::resource_cache::ResourceCache;
use crate::services::admin::{AdminAuthConfig, AdminAuthState};
use crate::services::auth::{AuthConfig, AuthState};

/// The infrastructure ports the application is built on.
///
/// Assembled by the binary's startup code and handed to
/// [`AppState::from_backends`]; bare-pool constructors derive them from a
/// single `db::Pool` instead.
pub struct Backends {
    /// Backend-agnostic record/registry data port; also backs the typed
    /// `db::auth::*` repositories via [`AuthState`].
    pub db: Arc<dyn Database>,
    /// Native sqlx pool, for the schema [`db::Manager`] and ledger/queue.
    pub pool: Pool,
    /// Audit-trail port.
    pub ledger: Arc<dyn Ledger>,
    /// Background-job port.
    pub queue: Arc<dyn Queue>,
    /// Telemetry port. `otel::noop()` when not wired to a real backend.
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
    /// Control-plane auth. Separate from `auth` so the two planes share no
    /// resolution code; `None` validator means the control plane is closed.
    admin_auth: AdminAuthState,
    /// In-process resource-metadata cache; see `middleware::resource_cache`.
    resources: ResourceCache,
    /// Defaults to `otel::noop()`.
    telemetry: otel::Handle,
}

impl AppState {
    /// Construct from a raw `db::Pool`, deriving `db`/`ledger`/`queue` from it
    /// and auth config from the environment. Use [`AppState::with_telemetry`]
    /// for real telemetry.
    ///
    /// # Errors
    /// Propagates `AuthConfig::from_env`'s failure to load the auth config
    /// (e.g. a production deployment with no `COOKIE_SIGNING_KEY`, or one
    /// shorter than 64 bytes).
    pub fn new(pool: Pool) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self::from_pool(pool, AuthConfig::from_env()?))
    }

    /// Construct with an explicit cookie signing key, for tests that mint
    /// session cookies signed with a key they control.
    ///
    /// # Errors
    /// See [`AppState::new`]; the explicit key only overrides the field
    /// after `from_env` has already succeeded.
    pub fn with_cookie_key(
        pool: Pool,
        cookie_signing_key: &[u8],
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let mut config = AuthConfig::from_env()?;
        config.cookie_signing_key = cookie_signing_key.to_vec();
        Ok(Self::from_pool(pool, config))
    }

    /// Construct with a fully-specified [`AuthConfig`], for OAuth integration
    /// tests that need a mock provider endpoint and a test `base_url`.
    pub fn with_auth_config(pool: Pool, config: AuthConfig) -> Self {
        Self::from_pool(pool, config)
    }

    /// Construct from an explicit [`Backends`] bundle plus a fully-specified
    /// [`AuthConfig`] — the composition path the integration-test harness
    /// needs to pin `base_url`/`providers`/the cookie key.
    pub fn from_parts(backends: Backends, auth_config: AuthConfig) -> Self {
        let Backends {
            db,
            pool,
            ledger,
            queue,
            telemetry,
        } = backends;
        let auth = AuthState::new(Arc::clone(&db), auth_config);
        let admin_auth =
            AdminAuthState::from_config(Arc::clone(&db), &AdminAuthConfig::from_env(), None);
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            admin_auth,
            resources: ResourceCache::new(),
            telemetry,
        }
    }

    /// Construct from a [`Backends`] bundle; auth config comes from the
    /// environment.
    ///
    /// # Errors
    /// See [`AppState::new`].
    pub fn from_backends(
        backends: Backends,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let Backends {
            db,
            pool,
            ledger,
            queue,
            telemetry,
        } = backends;
        let auth = AuthState::new(Arc::clone(&db), AuthConfig::from_env()?);
        let admin_auth =
            AdminAuthState::from_config(Arc::clone(&db), &AdminAuthConfig::from_env(), None);
        Ok(Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            admin_auth,
            resources: ResourceCache::new(),
            telemetry,
        })
    }

    /// Shared by every bare-pool constructor; builds with a no-op telemetry
    /// handle. Callers wanting real telemetry chain [`AppState::with_telemetry`].
    fn from_pool(pool: Pool, config: AuthConfig) -> Self {
        let telemetry = otel::noop();
        let db: Arc<dyn Database> =
            Arc::new(db::Postgres::new(pool.clone()).with_telemetry(Arc::clone(&telemetry)));
        let ledger: Arc<dyn Ledger> = Arc::new(
            ledger::PostgresLedger::new(pool.clone()).with_telemetry(Arc::clone(&telemetry)),
        );
        let queue: Arc<dyn Queue> = Arc::new(queue::PostgresQueue::new(pool.clone()));
        let auth = AuthState::new(Arc::clone(&db), config);
        let admin_auth =
            AdminAuthState::from_config(Arc::clone(&db), &AdminAuthConfig::from_env(), None);
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            admin_auth,
            resources: ResourceCache::new(),
            telemetry,
        }
    }

    /// Construct from a connection URL, e.g. `DATABASE_URL`.
    ///
    /// # Errors
    /// Also fails if `AuthConfig::from_env` does; see [`AppState::new`].
    pub async fn from_url(url: &str) -> db::DatabaseResult<Self> {
        let pg = db::Postgres::from_url(url).await?;
        let config = auth_config_from_env()?;
        Ok(Self::from_pool(pg.pool().clone(), config))
    }

    /// Construct from explicit [`db::ConnectOptions`], for callers that need
    /// to size the pool.
    ///
    /// # Errors
    /// Also fails if `AuthConfig::from_env` does; see [`AppState::new`].
    pub async fn connect(options: &db::ConnectOptions) -> db::DatabaseResult<Self> {
        let pg = db::Postgres::connect(options).await?;
        let config = auth_config_from_env()?;
        Ok(Self::from_pool(pg.pool().clone(), config))
    }

    /// Replace control-plane auth wholesale.
    ///
    /// `Server::run` uses this to install a dev issuer, which is the only
    /// way one ever reaches a running server.
    #[must_use]
    pub fn with_admin_auth(mut self, admin_auth: AdminAuthState) -> Self {
        self.admin_auth = admin_auth;
        self
    }

    /// Control-plane auth dependencies.
    pub(crate) const fn admin_auth(&self) -> &AdminAuthState {
        &self.admin_auth
    }

    /// The database port.
    pub fn db(&self) -> Arc<dyn Database> {
        Arc::clone(&self.db)
    }

    /// The native sqlx pool, for the schema [`db::Manager`] and the
    /// ledger/queue backends.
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

    /// The in-process resource-metadata cache. Cheap to clone.
    pub(crate) fn resource_cache(&self) -> ResourceCache {
        self.resources.clone()
    }

    /// The telemetry port.
    #[must_use]
    pub fn telemetry(&self) -> otel::Handle {
        Arc::clone(&self.telemetry)
    }

    /// Attach a telemetry handle, rebuilding the `db` and `ledger` ports over
    /// the same pool so they report too. Callers who supplied their own via
    /// [`Backends`] should set telemetry when constructing instead.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: otel::Handle) -> Self {
        self.db =
            Arc::new(db::Postgres::new(self.pool.clone()).with_telemetry(Arc::clone(&telemetry)));
        self.ledger = Arc::new(
            ledger::PostgresLedger::new(self.pool.clone()).with_telemetry(Arc::clone(&telemetry)),
        );
        // Propagate the newly-instrumented `db` port into `AuthState` too, or
        // its repositories keep querying through the stale no-telemetry `Arc`.
        self.auth.set_db(Arc::clone(&self.db));
        self.telemetry = telemetry;
        self
    }

    /// The auth dependency bundle used by the authentication middleware.
    pub(crate) const fn auth(&self) -> &AuthState {
        &self.auth
    }

    /// The outbound webhook fan-out service, built on demand.
    pub(crate) fn webhooks(&self) -> crate::services::webhook::WebhookService {
        crate::services::webhook::WebhookService::new(self.db(), self.queue(), self.telemetry())
    }

    /// The dynamic record data-plane service, built on demand.
    pub(crate) fn records(&self) -> crate::services::resource::ResourceService {
        crate::services::resource::ResourceService::new(
            self.db(),
            self.ledger(),
            self.queue(),
            self.webhooks(),
        )
    }
}

/// Load [`AuthConfig`] from the environment, translating a validation
/// failure into a [`db::DatabaseError`] so `from_url`/`connect` keep their
/// existing `db::DatabaseResult` return type instead of gaining a second
/// public error type.
fn auth_config_from_env() -> db::DatabaseResult<AuthConfig> {
    AuthConfig::from_env().map_err(|err| db::DatabaseError::Internal(err.to_string()))
}

// Lets `SignedCookieJar` resolve its signing `Key` under `AppState`.
impl FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.auth().cookie_key()
    }
}

// Lets the merged read-only `ledger` routes extract `State<Arc<dyn Ledger>>`.
impl FromRef<AppState> for Arc<dyn Ledger> {
    fn from_ref(state: &AppState) -> Self {
        state.ledger()
    }
}

// Lets the otel HTTP-instrumentation middleware extract `State<otel::Handle>`.
impl FromRef<AppState> for otel::Handle {
    fn from_ref(state: &AppState) -> Self {
        state.telemetry()
    }
}
