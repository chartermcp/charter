//! Request-time checks for auth mode and signup settings.

use crate::config::charter::{AuthMode, Charter};
use crate::support::api::ApiError;

pub fn charter() -> Charter {
    laravel::config().section::<Charter>().clone()
}

pub fn require_password_mode() -> Result<(), ApiError> {
    match charter().auth_mode() {
        Ok(AuthMode::Password) => Ok(()),
        Ok(AuthMode::Sso) => Err(ApiError::not_found("password authentication is disabled")),
        Err(error) => Err(ApiError::bad_request(error.to_string())),
    }
}

pub fn require_signup_enabled() -> Result<(), ApiError> {
    if charter().allows_signup() {
        Ok(())
    } else {
        Err(ApiError::forbidden("signups are disabled"))
    }
}

/// Providers with both client id and secret set in the environment.
pub fn configured_sso_providers() -> Vec<&'static str> {
    [
        ("google", "GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET"),
        ("github", "GITHUB_CLIENT_ID", "GITHUB_CLIENT_SECRET"),
        ("microsoft", "MICROSOFT_CLIENT_ID", "MICROSOFT_CLIENT_SECRET"),
    ]
    .into_iter()
    .filter(|(_, id, secret)| env_set(id) && env_set(secret))
    .map(|(name, _, _)| name)
    .collect()
}

fn env_set(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.trim().is_empty())
}
