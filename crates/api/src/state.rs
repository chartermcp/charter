//! Shared application state. A thin handle over the [`container::Container`]
//! that holds every singleton service; handlers reach them through the
//! accessors (`state.records()`, `state.auth()`, …). `FromRef` impls expose the
//! inner ports so the generic merged routers (`fields`/`webhooks`/`ledger`) and
//! the `require_setup` gate (which probes the `setup` table over `Pool`) can
//! pull what they need.
//!
//! Services are wired in at boot by the [`crate::providers`] modules, run in
//! dependency order by [`AppState::new`]. The container is shared behind an
//! `Arc`, so `AppState` stays cheap to `Clone` (axum clones it per request).

use std::sync::Arc;

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use container::{Container, ServiceProvider};
use db::{Database, Ledger, Pool};
use queue::Queue;

use crate::providers::database::DatabaseProvider;
use crate::providers::ledger::LedgerProvider;
use crate::providers::pool::PoolProvider;
use crate::providers::queue::QueueProvider;
use crate::providers::services::{
    AuthProvider, FieldProvider, InstallProvider, PermissionProvider, RegistryResourceProvider,
    ResourceProvider, WebhookProvider,
};
use crate::services::auth::AuthService;
use crate::services::auth::config::AuthConfig;
use crate::services::field::FieldService;
use crate::services::install::{InstallConfig, InstallService};
use crate::services::permission::PermissionService;
use crate::services::registry_resource::RegistryResourceService;
use crate::services::resource::ResourceService;
use crate::services::webhook::WebhookService;

/// The infrastructure ports the application is built on.
///
/// The composition root (`src/serve.rs`) chooses the concrete backends and
/// hands them to [`AppState::new`], which registers them in the container via
/// the [`crate::providers`] modules.
pub struct Backends {
    /// Backend-agnostic record/registry data port.
    pub db: Arc<dyn Database>,
    /// Native sqlx pool, for the parts not yet on the `Database` port (the
    /// merged `webhooks`/`ledger` routers and the setup store).
    pub pool: Pool,
    /// Audit-trail port.
    pub ledger: Arc<dyn Ledger>,
    /// Background-job port (CSV import dispatch).
    pub queue: Arc<dyn Queue>,
}

#[derive(Clone)]
pub struct AppState {
    container: Arc<Container>,
}

impl AppState {
    pub fn new(backends: Backends, auth_config: AuthConfig, install: InstallConfig) -> Self {
        let Backends {
            db,
            pool,
            ledger,
            queue,
        } = backends;

        // Providers run in dependency order: infrastructure ports first, then
        // the domain services that resolve them (webhooks before records; auth
        // before the installer).
        let providers: Vec<Box<dyn ServiceProvider>> = vec![
            Box::new(DatabaseProvider { db }),
            Box::new(LedgerProvider { ledger }),
            Box::new(QueueProvider { queue }),
            Box::new(PoolProvider { pool }),
            Box::new(WebhookProvider),
            Box::new(ResourceProvider),
            Box::new(RegistryResourceProvider),
            Box::new(PermissionProvider),
            Box::new(FieldProvider),
            Box::new(AuthProvider {
                config: auth_config,
            }),
            Box::new(InstallProvider { install }),
        ];

        let mut container = Container::new();
        for provider in providers {
            provider.register(&mut container);
        }

        // Boot-time wiring check: every handler-facing service is present, so a
        // missing or misordered provider fails at startup rather than on the
        // first request. (Ports are already validated by the providers above,
        // which resolve them during construction.)
        assert!(
            container.contains::<WebhookService>()
                && container.contains::<ResourceService>()
                && container.contains::<RegistryResourceService>()
                && container.contains::<PermissionService>()
                && container.contains::<FieldService>()
                && container.contains::<AuthService>()
                && container.contains::<InstallService>()
                && container.contains::<Pool>(),
            "AppState constructed with a missing service provider",
        );

        Self {
            container: Arc::new(container),
        }
    }

    /// The backend-agnostic record/registry data port.
    #[must_use]
    pub fn db(&self) -> Arc<dyn Database> {
        self.container.resolve_dyn::<dyn Database>()
    }

    /// The native sqlx pool, for the parts not yet on the `Database` port.
    #[must_use]
    pub fn pool(&self) -> Pool {
        self.container.resolve::<Pool>().as_ref().clone()
    }

    /// Auth service + dependency bundle behind `/api/auth/*`.
    #[must_use]
    pub(crate) fn auth(&self) -> Arc<AuthService> {
        self.container.resolve::<AuthService>()
    }

    /// Dynamic record data-plane service (`state.records()`).
    #[must_use]
    pub(crate) fn records(&self) -> Arc<ResourceService> {
        self.container.resolve::<ResourceService>()
    }

    /// Registry resource CRUD service.
    #[must_use]
    pub(crate) fn resources(&self) -> Arc<RegistryResourceService> {
        self.container.resolve::<RegistryResourceService>()
    }

    /// Permission registry service.
    #[must_use]
    pub(crate) fn permissions(&self) -> Arc<PermissionService> {
        self.container.resolve::<PermissionService>()
    }

    /// Field registry service.
    #[must_use]
    pub(crate) fn fields(&self) -> Arc<FieldService> {
        self.container.resolve::<FieldService>()
    }

    /// Webhook dispatch/registry service.
    #[must_use]
    pub(crate) fn webhooks(&self) -> Arc<WebhookService> {
        self.container.resolve::<WebhookService>()
    }

    /// Install service behind `/v1/metadata/setup`.
    #[must_use]
    pub(crate) fn installer(&self) -> Arc<InstallService> {
        self.container.resolve::<InstallService>()
    }
}

// Lets `SignedCookieJar` resolve its signing `Key` under `AppState` (used by
// the `Principal` extractor and every auth handler that takes a jar).
impl FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.auth().cookie_key.clone()
    }
}

// Lets the registry handlers and the merged `webhooks` crate extract
// `State<Arc<dyn Database>>` — the backend-agnostic port their repositories
// are built on.
impl FromRef<AppState> for Arc<dyn Database> {
    fn from_ref(state: &AppState) -> Self {
        state.db()
    }
}

// Lets the `webhooks`/`ledger` crates' handlers (and `fields` audit writes)
// extract `State<Pool>` when their routers are merged in.
impl FromRef<AppState> for Pool {
    fn from_ref(state: &AppState) -> Self {
        state.pool()
    }
}
