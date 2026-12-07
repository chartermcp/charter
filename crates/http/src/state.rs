//! Handler-facing application state: the infrastructure backends later
//! subsystems build on ([`database::db::Database`] port, native [`Pool`], [`Ledger`] and
//! [`Queue`]) plus the [`AuthState`] auth-dependency bundle used by the
//! authentication middleware.

use std::sync::Arc;

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use database::db::{Database, Ledger, Pool};
use database::jobs::Queue;

use crate::middleware::resource_cache::ResourceCache;
use crate::services::auth::config::RuntimeProfile;
use crate::services::auth::{AuthConfig, AuthState};
use crate::services::control_plane::{ControlPlaneAuth, LocalAdminAuth};
use crate::services::mail::Mailer;

/// The infrastructure ports the application is built on.
///
/// Assembled by the binary's startup code and handed to
/// [`AppState::from_backends`]; bare-pool constructors derive them from a
/// single `database::db::Pool` instead.
pub struct Backends {
    /// Backend-agnostic record/registry data port; also backs the typed
    /// `database::db::auth::*` repositories via [`AuthState`].
    pub db: Arc<dyn Database>,
    /// Native sqlx pool, for the schema [`database::db::Manager`] and ledger/queue.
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
    /// Decides who reaches `/registry`, `/mcp` and `/api/admin`. Defaults to
    /// [`LocalAdminAuth`]; an add-on swaps its own in.
    control_plane_auth: Arc<dyn ControlPlaneAuth>,
    /// In-process resource-metadata cache; see `middleware::resource_cache`.
    resources: ResourceCache,
    /// Defaults to `otel::noop()`.
    telemetry: otel::Handle,
    /// Process-local lifecycle bus for Server-Sent Events on resource GETs.
    lifecycle_bus: crate::services::lifecycle_bus::SharedLifecycleBus,
    /// Outbound mailer (smtp / log).
    mailer: Mailer,
}

impl AppState {
    /// Construct from a raw `database::db::Pool`, deriving `db`/`ledger`/`queue` from it
    /// and auth config from the environment. Use [`AppState::with_telemetry`]
    /// for real telemetry.
    ///
    /// # Errors
    /// Propagates `AuthConfig::from_env`'s failure to load the auth config:
    /// no `COOKIE_SIGNING_KEY` where `profile` forbids the built-in one, or a
    /// key shorter than 64 bytes.
    pub fn new(pool: Pool, profile: RuntimeProfile) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self::from_pool(pool, AuthConfig::from_env(profile)?))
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
        profile: RuntimeProfile,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let mut config = AuthConfig::from_env(profile)?;
        config.cookie_signing_key = cookie_signing_key.to_vec();
        config.token_signing_key = kernel::access_token::derive_token_key(cookie_signing_key);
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
        let mailer = crate::services::mail::mailer_from_env(Arc::clone(&queue))
            .unwrap_or_else(|_| fallback_log_mailer(Arc::clone(&queue)));
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            control_plane_auth: Arc::new(LocalAdminAuth),
            resources: ResourceCache::new(),
            telemetry,
            lifecycle_bus: Arc::new(crate::services::lifecycle_bus::LifecycleEventBus::new()),
            mailer,
        }
    }

    /// Construct from a [`Backends`] bundle; auth config comes from the
    /// environment.
    ///
    /// # Errors
    /// See [`AppState::new`].
    pub fn from_backends(
        backends: Backends,
        profile: RuntimeProfile,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let Backends {
            db,
            pool,
            ledger,
            queue,
            telemetry,
        } = backends;
        let auth = AuthState::new(Arc::clone(&db), AuthConfig::from_env(profile)?);
        let mailer = crate::services::mail::mailer_from_env(Arc::clone(&queue))?;
        Ok(Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            control_plane_auth: Arc::new(LocalAdminAuth),
            resources: ResourceCache::new(),
            telemetry,
            lifecycle_bus: Arc::new(crate::services::lifecycle_bus::LifecycleEventBus::new()),
            mailer,
        })
    }

    /// Shared by every bare-pool constructor; builds with a no-op telemetry
    /// handle. Callers wanting real telemetry chain [`AppState::with_telemetry`].
    fn from_pool(pool: Pool, config: AuthConfig) -> Self {
        let telemetry = otel::noop();
        let db = database::db::database_for_pool(&pool, Arc::clone(&telemetry));
        let ledger = database::ledger::ledger_for_pool(&pool, Arc::clone(&telemetry));
        let queue: Arc<dyn Queue> = Arc::new(database::jobs::PostgresQueue::new(pool.as_postgres().clone()));
        let auth = AuthState::new(Arc::clone(&db), config);
        let mailer = crate::services::mail::mailer_from_env(Arc::clone(&queue))
            .unwrap_or_else(|_| fallback_log_mailer(Arc::clone(&queue)));
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            control_plane_auth: Arc::new(LocalAdminAuth),
            resources: ResourceCache::new(),
            telemetry,
            lifecycle_bus: Arc::new(crate::services::lifecycle_bus::LifecycleEventBus::new()),
            mailer,
        }
    }

    /// Construct from a connection URL, e.g. `DATABASE_URL`.
    ///
    /// # Errors
    /// Also fails if `AuthConfig::from_env` does; see [`AppState::new`].
    pub async fn from_url(url: &str, profile: RuntimeProfile) -> database::db::DatabaseResult<Self> {
        let pool = database::db::connect(&database::db::ConnectOptions::new(url))
            .await
            .map_err(database::db::DatabaseError::from)?;
        let config = auth_config_from_env(profile)?;
        Ok(Self::from_pool(pool, config))
    }

    /// Construct from explicit [`database::db::ConnectOptions`], for callers that need
    /// to size the pool.
    ///
    /// # Errors
    /// Also fails if `AuthConfig::from_env` does; see [`AppState::new`].
    pub async fn connect(
        options: &database::db::ConnectOptions,
        profile: RuntimeProfile,
    ) -> database::db::DatabaseResult<Self> {
        let pool = database::db::connect(options)
            .await
            .map_err(database::db::DatabaseError::from)?;
        let config = auth_config_from_env(profile)?;
        Ok(Self::from_pool(pool, config))
    }

    /// Replace control-plane auth wholesale, e.g. with an add-on's provider.
    #[must_use]
    pub fn with_control_plane_auth(mut self, auth: Arc<dyn ControlPlaneAuth>) -> Self {
        self.control_plane_auth = auth;
        self
    }

    /// Whoever decides control-plane access for this deployment.
    pub(crate) fn control_plane_auth(&self) -> &dyn ControlPlaneAuth {
        self.control_plane_auth.as_ref()
    }

    /// The database port.
    pub fn db(&self) -> Arc<dyn Database> {
        Arc::clone(&self.db)
    }

    /// The native sqlx pool, for the schema [`database::db::Manager`] and the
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
        self.db = database::db::database_for_pool(&self.pool, Arc::clone(&telemetry));
        self.ledger = database::ledger::ledger_for_pool(&self.pool, Arc::clone(&telemetry));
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

    /// The outbound mailer.
    #[must_use]
    pub const fn mailer(&self) -> &Mailer {
        &self.mailer
    }

    /// Replace the mailer (tests).
    #[must_use]
    pub fn with_mailer(mut self, mailer: Mailer) -> Self {
        self.mailer = mailer;
        self
    }

    /// Process-local lifecycle bus for Resource MCP (same bus as REST SSE).
    pub(crate) fn shared_lifecycle_bus(&self) -> crate::services::lifecycle_bus::SharedLifecycleBus {
        Arc::clone(&self.lifecycle_bus)
    }

    /// Full-parity `/v1` Tower service (`database::v1` handlers + `resource_context`).
    ///
    /// Nested at `/v1` by [`crate::router`].
    pub fn runtime(&self) -> axum::Router {
        crate::router::v1_records_service(self.clone())
    }
}

impl crate::handlers::records::RecordsState for AppState {
    fn records_telemetry(&self) -> otel::Handle {
        Arc::clone(&self.telemetry)
    }

    fn resource_service(&self) -> database::v1::ResourceService {
        let lifecycle = Arc::clone(&self.lifecycle_bus);
        database::v1::ResourceService::new(
            self.db(),
            self.ledger(),
            self.queue(),
            Arc::new(self.webhooks()),
            lifecycle,
        )
    }

    fn lifecycle_bus(&self) -> crate::services::lifecycle_bus::SharedLifecycleBus {
        Arc::clone(&self.lifecycle_bus)
    }

    fn forget_cached_resources(&self) {
        self.resource_cache().invalidate_all();
    }
}

fn fallback_log_mailer(queue: Arc<dyn Queue>) -> Mailer {
    use crate::services::mail::transport::LogTransport;
    use crate::services::mail::{Address, MailConfig, MailerKind};
    let transport: Arc<dyn crate::services::mail::transport::Transport> = Arc::new(LogTransport);
    crate::jobs::mail_send::install_transport(Arc::clone(&transport));
    Mailer::new(
        MailConfig {
            mailer: MailerKind::Log,
            from: Some(Address::with_name("noreply@localhost", "Charter")),
            smtp: None,
        },
        transport,
        queue,
    )
}

/// Load [`AuthConfig`] from the environment, translating a validation
/// failure into a [`database::db::DatabaseError`] so `from_url`/`connect` keep their
/// existing `database::db::DatabaseResult` return type instead of gaining a second
/// public error type.
fn auth_config_from_env(profile: RuntimeProfile) -> database::db::DatabaseResult<AuthConfig> {
    AuthConfig::from_env(profile).map_err(|err| database::db::DatabaseError::Internal(err.to_string()))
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
