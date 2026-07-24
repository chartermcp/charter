//! Providers for the constructed domain services (handler → service →
//! repository). Each resolves its ports/dependencies from the container and
//! registers the service it builds, so [`AppState::new`] must run them after the
//! infrastructure-port providers and in dependency order (webhooks before
//! records; auth before the installer).
//!
//! [`AppState::new`]: crate::AppState::new

use container::{Container, ServiceProvider};
use db::{Database, Ledger, Pool};
use queue::Queue;

use crate::services::auth::AuthService;
use crate::services::auth::config::AuthConfig;
use crate::services::install::{InstallConfig, InstallService};
use crate::services::resource::ResourceService;
use crate::services::webhook::WebhookService;

/// Webhook dispatch service. Depends on the database and queue ports.
pub(crate) struct WebhookProvider;

impl ServiceProvider for WebhookProvider {
    fn register(&self, container: &mut Container) {
        let db = container.resolve_dyn::<dyn Database>();
        let queue = container.resolve_dyn::<dyn Queue>();
        container.register(WebhookService::new(db, queue));
    }
}

/// Dynamic record data-plane service (`state.records`). Depends on the database,
/// ledger, and queue ports plus the [`WebhookService`].
pub(crate) struct ResourceProvider;

impl ServiceProvider for ResourceProvider {
    fn register(&self, container: &mut Container) {
        let db = container.resolve_dyn::<dyn Database>();
        let ledger = container.resolve_dyn::<dyn Ledger>();
        let queue = container.resolve_dyn::<dyn Queue>();
        let webhooks = container.resolve::<WebhookService>().as_ref().clone();
        container.register(ResourceService::new(db, ledger, queue, webhooks));
    }
}

/// Auth service (`state.auth`): principal resolution, repositories, and the
/// `/api/auth/*` business logic. Depends on the sqlx [`Pool`] and carries the
/// [`AuthConfig`].
pub(crate) struct AuthProvider {
    pub(crate) config: AuthConfig,
}

impl ServiceProvider for AuthProvider {
    fn register(&self, container: &mut Container) {
        let pool = container.resolve::<Pool>().as_ref().clone();
        container.register(AuthService::new(pool, self.config.clone()));
    }
}

/// Install service (`state.installer`) behind `/v1/metadata/setup`. Depends on
/// the [`AuthService`] and the sqlx [`Pool`], and carries the [`InstallConfig`].
pub(crate) struct InstallProvider {
    pub(crate) install: InstallConfig,
}

impl ServiceProvider for InstallProvider {
    fn register(&self, container: &mut Container) {
        let auth = container.resolve::<AuthService>().as_ref().clone();
        let pool = container.resolve::<Pool>().as_ref().clone();
        container.register(InstallService::new(auth, pool, self.install.clone()));
    }
}
