pub mod auto_migrate;
pub mod license;
pub mod webhooks;

use std::ffi::OsStr;

pub use auto_migrate::AutoMigrateServiceProvider;
pub use license::LicenseServiceProvider;
pub use webhooks::WebhookServiceProvider;

fn is_invoked_as(commands: &[&str]) -> bool {
    is_invoked_as_for(std::env::args_os(), commands)
}

fn is_invoked_as_for(args: impl IntoIterator<Item = impl AsRef<OsStr>>, commands: &[&str]) -> bool {
    args.into_iter()
        .skip(1)
        .find(|arg| !arg.as_ref().to_string_lossy().starts_with('-'))
        .is_some_and(|arg| commands.iter().any(|command| arg.as_ref() == *command))
}

#[cfg(test)]
mod tests {
    use super::is_invoked_as_for;

    #[test]
    fn the_command_is_the_first_argument_that_is_not_a_flag() {
        assert!(is_invoked_as_for(["charter", "version"], &["version"]));
        assert!(is_invoked_as_for(["charter", "--json", "version"], &["version"]));
        assert!(is_invoked_as_for(["charter", "version", "--json"], &["version"]));
        assert!(!is_invoked_as_for(["charter"], &["version"]));
        assert!(!is_invoked_as_for(["charter", "new"], &["version"]));
        assert!(!is_invoked_as_for(["charter", "serve", "version"], &["version"]));
    }
}
