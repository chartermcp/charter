//! Control-plane auth configuration.
//!
//! Kept separate from [`AuthConfig`](crate::services::auth::AuthConfig) rather
//! than folded into it. `AuthConfig` is built as a struct literal at several
//! call sites (including the integration harness), so adding control-plane
//! fields there would force every one of them to change just to compile — and
//! would blur the plane boundary this restructure exists to draw.

use std::time::Duration;

/// Where control-plane tokens come from, and how strictly they're judged.
///
/// `issuer` is an `Option` on purpose: unset means the control plane fails
/// closed on every request. There is no configuration of this type that leaves
/// `/v1/metadata` open.
#[derive(Debug, Clone, Default)]
pub struct AdminAuthConfig {
    /// Expected `iss`. `None` disables control-plane access entirely.
    pub issuer: Option<String>,
    /// Expected `aud`. Defaults to the client id.
    pub audience: Option<String>,
    /// How long a fetched JWKS is served before a refresh is attempted.
    pub jwks_refresh_interval: Option<Duration>,
    /// Minimum gap between forced refreshes, bounding how hard an unknown
    /// `kid` can make Charter hammer the IdP.
    pub jwks_forced_refresh_cooldown: Option<Duration>,
    /// Longest token lifetime accepted regardless of the issuer's `exp`.
    pub max_token_lifetime: Option<Duration>,
}

impl AdminAuthConfig {
    /// Read from the environment.
    ///
    /// Every variable is optional, and the absence of `OIDC_ISSUER_URL` is the
    /// safe default: the control plane refuses everything rather than falling
    /// back to something permissive.
    #[must_use]
    pub fn from_env() -> Self {
        let issuer = non_empty("OIDC_ISSUER_URL");
        // Most issuers set `aud` to the client id, so defaulting saves a
        // third mandatory variable in the common case.
        let audience = non_empty("OIDC_AUDIENCE").or_else(|| non_empty("OIDC_CLIENT_ID"));

        Self {
            issuer,
            audience,
            jwks_refresh_interval: secs("OIDC_JWKS_REFRESH_INTERVAL_SECS"),
            jwks_forced_refresh_cooldown: secs("OIDC_JWKS_FORCED_REFRESH_COOLDOWN_SECS"),
            max_token_lifetime: secs("OIDC_MAX_TOKEN_LIFETIME_SECS"),
        }
    }

    /// Build the `oidc` config, or `None` when the control plane is disabled.
    ///
    /// An issuer without an audience is a misconfiguration, not a reason to
    /// skip audience checking: without `aud`, a token minted for any other
    /// client of the same realm would be accepted here. Refuse instead.
    #[must_use]
    pub(crate) fn to_oidc(&self) -> Option<oidc::OidcConfig> {
        let issuer = self.issuer.as_deref()?;
        let Some(audience) = self.audience.as_deref() else {
            tracing::error!(
                "OIDC_ISSUER_URL is set but neither OIDC_AUDIENCE nor OIDC_CLIENT_ID is; \
                 refusing to validate tokens without an audience check. The control \
                 plane will reject every request until one is configured.",
            );
            return None;
        };

        let mut config = oidc::OidcConfig::new(issuer, audience);
        if let Some(v) = self.jwks_refresh_interval {
            config.jwks_refresh_interval = v;
        }
        if let Some(v) = self.jwks_forced_refresh_cooldown {
            config.forced_refresh_cooldown = v;
        }
        if let Some(v) = self.max_token_lifetime {
            config.max_token_lifetime = v;
        }
        Some(config)
    }
}

fn non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn secs(key: &str) -> Option<Duration> {
    std::env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unset_issuer_disables_the_control_plane() {
        let config = AdminAuthConfig::default();
        assert!(
            config.to_oidc().is_none(),
            "no issuer must mean no control-plane access"
        );
    }

    /// An issuer with no audience is refused rather than silently validated
    /// without an audience check — that would accept any token from the realm.
    #[test]
    fn an_issuer_without_an_audience_is_refused() {
        let config = AdminAuthConfig {
            issuer: Some("https://idp.test/realms/charter".to_owned()),
            ..Default::default()
        };
        assert!(config.to_oidc().is_none());
    }

    #[test]
    fn a_complete_config_normalizes_the_issuer() {
        let config = AdminAuthConfig {
            issuer: Some("https://idp.test/realms/charter/".to_owned()),
            audience: Some("charter".to_owned()),
            ..Default::default()
        };
        let oidc = config.to_oidc().expect("enabled");
        assert_eq!(oidc.issuer, "https://idp.test/realms/charter");
        assert_eq!(oidc.audience, "charter");
    }

    #[test]
    fn overrides_are_applied() {
        let config = AdminAuthConfig {
            issuer: Some("https://idp.test".to_owned()),
            audience: Some("charter".to_owned()),
            max_token_lifetime: Some(Duration::from_secs(120)),
            ..Default::default()
        };
        let oidc = config.to_oidc().expect("enabled");
        assert_eq!(oidc.max_token_lifetime, Duration::from_secs(120));
    }
}
