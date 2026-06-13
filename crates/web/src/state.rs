//! Shared application state. Holds the storage/ports plus the constructed
//! services the handlers call (`state.records.list(...)`,
//! `state.resources.get(...)`, …). `FromRef` impls expose the inner ports so
//! the generic merged routers (`fields`/`webhooks`/`ledger`) and the shared
//! `require_setup` gate can pull what they need.

use std::sync::Arc;

use auth::AuthState;
use axum::extract::FromRef;
use db::{Database, Ledger, Pool};
use queue::Queue;
use setup::SetupState;

use crate::services::install::{InstallConfig, InstallService};
use crate::services::permission::PermissionService;
use crate::services::registry_resource::RegistryResourceService;
use crate::services::resource::ResourceService;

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
    /// Shared install-state flag gating the data plane, auth surface, and the
    /// registry routes — one install opens every gate at once.
    pub setup: SetupState,
    /// Install verification config for `/v1/metadata/setup`.
    pub install: InstallConfig,

    // Constructed services (handler → service → repositories).
    pub(crate) records: ResourceService,
    pub(crate) resources: RegistryResourceService,
    pub(crate) permissions: PermissionService,
    pub(crate) installer: InstallService,
}

impl AppState {
    pub fn new(
        db: Arc<dyn Database>,
        pool: Pool,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
        auth: AuthState,
        setup: SetupState,
        install: InstallConfig,
    ) -> Self {
        let records =
            ResourceService::new(Arc::clone(&db), Arc::clone(&ledger), Arc::clone(&queue));
        let resources = RegistryResourceService::new(Arc::clone(&db), Arc::clone(&ledger));
        let permissions = PermissionService::new(Arc::clone(&db), Arc::clone(&ledger));
        let installer =
            InstallService::new(auth.clone(), pool.clone(), setup.clone(), install.clone());
        Self {
            db,
            pool,
            ledger,
            queue,
            auth,
            setup,
            install,
            records,
            resources,
            permissions,
            installer,
        }
    }
}

// Required so middleware holding `State<AppState>` can use the `Principal`
// extractor, which is parameterized on `AuthState`.
impl FromRef<AppState> for AuthState {
    fn from_ref(state: &AppState) -> Self {
        state.auth.clone()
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

// Lets the merged `fields` crate extract `State<FieldService>`. The service is
// cheap to build (two `Arc` ports), so it is constructed on demand rather than
// stored on `AppState`.
impl FromRef<AppState> for fields::FieldService {
    fn from_ref(state: &AppState) -> Self {
        Self::new(Arc::clone(&state.db), Arc::clone(&state.ledger))
    }
}

// Lets the `webhooks`/`ledger` crates' handlers (and `fields` audit writes)
// extract `State<Pool>` when their routers are merged in.
impl FromRef<AppState> for Pool {
    fn from_ref(state: &AppState) -> Self {
        state.pool.clone()
    }
}

// Lets the shared `setup::require_setup` gate pull the ready-flag out.
impl FromRef<AppState> for SetupState {
    fn from_ref(state: &AppState) -> Self {
        state.setup.clone()
    }
}
