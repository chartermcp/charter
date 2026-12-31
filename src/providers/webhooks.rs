//! Boot-time webhook env warnings.

use laravel::config::{Config, Env};
use laravel::container::Container;
use laravel::foundation::ServiceProvider;

use crate::config::webhooks::WebhookEnv;

pub struct WebhookServiceProvider;

impl ServiceProvider for WebhookServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(WebhookEnv::capture(env));
    }

    async fn boot(&self, _app: &Container) -> laravel::Result<()> {
        // `version` has to stay quiet when Postgres is down...
        if super::is_invoked_as(&["version"]) {
            return Ok(());
        }

        crate::support::webhooks::warn_missing_env_on_boot().await;
        Ok(())
    }
}
