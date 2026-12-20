//! Boot-time license warning for serve and other long-running commands.

use laravel::container::Container;
use laravel::foundation::ServiceProvider;

/// Warns when a public host is unlicensed. Never refuses to start.
pub struct LicenseServiceProvider;

impl ServiceProvider for LicenseServiceProvider {
    async fn boot(&self, _app: &Container) -> laravel::Result<()> {
        crate::support::license::warn_if_unlicensed_on_boot().await;
        Ok(())
    }
}
