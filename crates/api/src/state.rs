//! Shared application state. Holds the storage/ports plus the constructed
//! services the handlers call (`state.records.list(...)`,
//! `state.resources.get(...)`, …). `FromRef` impls expose the inner ports so
//! the generic merged routers (`fields`/`webhooks`/`ledger`) and the
//! `require_setup` gate (which probes the `setup` table over `Pool`) can pull
//! what they need.

use std::sync::Arc;

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use db::{Database, Ledger, Pool};
use queue::Queue;

use crate::services::auth::AuthService;
use crate::services::auth::state::AuthState;
use crate::services::field::FieldService;
use crate::services::install::{InstallConfig, InstallService};
use crate::services::permission::PermissionService;
use crate::services::registry_resource::RegistryResourceService;
use crate::services::resource::ResourceService;
use crate::services::webhook::WebhookService;

#[derive(Clone)]
pub struct AppState {
    /// Backend-agnostic record/registry data port.
    pub db: Arc<dyn Database>,
    /// Native sqlx pool, retained for the parts not yet on the `Database` port
    /// (the merged `webhooks`/`ledger` routers and the setup store).
    pub pool: Pool,
    /// Audit-trail port.
    pub ledger: Arc<dyn Ledger>,
    /// Background-job port (CSV import dispatch).
    pub queue: Arc<dyn Queue>,
    /// Authentication state (principal resolution, repositories).
    pub auth: AuthState,
    /// Auth business-logic service (handler → service → repositories).
    pub(crate) authn: AuthService,
    /// Install verification config for `/v1/metadata/setup`.
    pub install: InstallConfig,

    // Constructed services (handler → service → repositories).
    pub(crate) records: ResourceService,
    pub(crate) resources: RegistryResourceService,
    pub(crate) permissions: PermissionService,
    pub(crate) fields: FieldService,
    pub(crate) webhooks: WebhookService,
    pub(crate) installer: InstallService,
}

impl AppState {
    pub fn new(
        db: Arc<dyn Database>,
        pool: Pool,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
        auth: AuthState,
        install: InstallConfig,
    ) -> Self {
        let webhooks =
            WebhookService::new(Arc::clone(&db), Arc::clone(&ledger), Arc::clone(&queue));
        let records = ResourceService::new(
            Arc::clone(&db),
            Arc::clone(&ledger),
            Arc::clone(&queue),
            webhooks.clone(),
        );
        let resources = RegistryResourceService::new(Arc::clone(&db), Arc::clone(&ledger));
        let permissions = PermissionService::new(Arc::clone(&db), Arc::clone(&ledger));
        let fields = FieldService::new(Arc::clone(&db), Arc::clone(&ledger));
        let installer = InstallService::new(auth.clone(), pool.clone(), install.clone());
        let authn = AuthService::new(auth.clone());
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            authn,
            install,
            records,
            resources,
            permissions,
            fields,
            webhooks,
            installer,
        }
    }
}

// Lets `SignedCookieJar` resolve its signing `Key` under `AppState` (used by
// the `Principal` extractor and every auth handler that takes a jar).
impl FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.auth.cookie_key.clone()
    }
}

// Lets the registry handlers and the merged `webhooks` crate extract
// `State<Arc<dyn Database>>` — the backend-agnostic port their repositories
// are built on.
impl FromRef<AppState> for Arc<dyn Database> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(&state.db)
    }
}

// Lets the `webhooks`/`ledger` crates' handlers (and `fields` audit writes)
// extract `State<Pool>` when their routers are merged in.
impl FromRef<AppState> for Pool {
    fn from_ref(state: &AppState) -> Self {
        state.pool.clone()
    }
}
