//! Auth configuration loaded from the environment at startup: cookie signing
//! key, session TTL, password policy, email-login toggles, and OAuth
//! provider config.

use std::time::Duration;

use axum_extra::extract::cookie::Key;

use crate::services::auth::oauth::{OAuthProviders, Provider};

#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// HMAC key used to sign session cookies; padded/truncated to 64 bytes.
    pub cookie_signing_key: Vec<u8>,
    /// Lifetime of a fresh session row.
    pub session_ttl: Duration,
    /// Whether to set the `Secure` cookie attribute. Off in dev, on in prod.
    pub cookie_secure: bool,
    /// Whether `/sign-up/email` + `/sign-in/email` are accepting requests.
    pub email_password_enabled: bool,
    /// Whether `/sign-in/email` rejects unverified accounts.
    pub require_email_verification: bool,
    /// Role assigned to new users when no other role is specified.
    pub default_role: String,
    /// Public base URL of this server; used for the OAuth `redirect_uri` and
    /// the default post-login redirect target.
    pub base_url: String,
    /// Whitelist of origins accepted as `callbackURL` on the OAuth authorize
    /// endpoint, in addition to `base_url`.
    pub trusted_origins: Vec<String>,
    /// Password requirements + the password-signup toggle. `signup_enabled`
    /// gates only sign-up, whereas `email_password_enabled` gates both.
    pub password_policy: credentials::PasswordPolicy,
    /// Per-provider OAuth client config (Google, GitHub, ...).
    pub providers: OAuthProviders,
    /// Peer IPs whose `X-Forwarded-For`/`X-Real-Ip` headers are honored;
    /// empty means trust none.
    pub trusted_proxies: Vec<std::net::IpAddr>,
}

/// Whether `APP_ENV` names a production environment.
#[must_use]
pub fn is_production() -> bool {
    matches!(
        std::env::var("APP_ENV").as_deref(),
        Ok("production" | "prod")
    )
}

impl AuthConfig {
    /// Load from environment variables, falling back to dev-safe defaults.
    pub fn from_env() -> Self {
        let cookie_secure = is_production();

        let cookie_signing_key = std::env::var("COOKIE_SIGNING_KEY")
            .ok()
            .and_then(|s| {
                let bytes = s.into_bytes();
                if bytes.is_empty() { None } else { Some(bytes) }
            })
            .unwrap_or_else(|| {
                use rand::Rng;
                if cookie_secure {
                    tracing::error!(
                        "COOKIE_SIGNING_KEY is unset in a production environment; \
                         falling back to a randomly generated per-process key. \
                         Session cookies will be invalidated on every restart."
                    );
                    let mut rng_bytes = [0u8; 64];
                    rand::rng().fill_bytes(&mut rng_bytes);
                    rng_bytes.to_vec()
                } else {
                    // Dev-only deterministic key, >= 64 bytes for SignedCookieJar.
                    b"charter-dev-cookie-signing-key-do-not-use-in-production-aaaaaaaaaaaaaaaaaaaaa"
                        .to_vec()
                }
            });

        let session_ttl_secs: u64 = std::env::var("SESSION_TTL_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(7 * 24 * 60 * 60);

        let email_password_enabled =
            std::env::var("ENABLE_EMAIL_PASSWORD_LOGIN").map_or(true, |v| v != "false");

        let require_email_verification =
            std::env::var("REQUIRE_EMAIL_VERIFICATION").is_ok_and(|v| v == "true");

        let default_role =
            std::env::var("CHARTER_DEFAULT_ROLE").unwrap_or_else(|_| "user".to_owned());

        let base_url =
            std::env::var("CHARTER_BASE_URL").unwrap_or_else(|_| "http://localhost:8000".into());

        let trusted_origins: Vec<String> = std::env::var("CHARTER_TRUSTED_ORIGINS")
            .ok()
            .map(|csv| {
                csv.split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let trusted_proxies: Vec<std::net::IpAddr> = std::env::var("CHARTER_TRUSTED_PROXIES")
            .ok()
            .map(|csv| {
                csv.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| match s.parse() {
                        Ok(ip) => Some(ip),
                        Err(err) => {
                            tracing::warn!(
                                value = s,
                                error = %err,
                                "ignoring unparseable CHARTER_TRUSTED_PROXIES entry"
                            );
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        Self {
            cookie_signing_key,
            session_ttl: Duration::from_secs(session_ttl_secs),
            cookie_secure,
            email_password_enabled,
            require_email_verification,
            default_role,
            base_url,
            trusted_origins,
            password_policy: credentials::PasswordPolicy::from_env(),
            providers: OAuthProviders::from_env(),
            trusted_proxies,
        }
    }

    /// Build the `SignedCookieJar` signing key from the raw bytes.
    pub(crate) fn cookie_key(&self) -> Key {
        Key::from(&self.cookie_signing_key)
    }

    /// `{base_url}/api/auth/oauth/{provider}/callback`; must match what's
    /// registered with the IdP.
    pub fn callback_redirect_url(&self, provider: Provider) -> String {
        format!(
            "{}/api/auth/oauth/{}/callback",
            self.base_url.trim_end_matches('/'),
            provider.as_str()
        )
    }

    /// Guards against open redirects: accepts a `callbackURL` only if its
    /// origin matches `base_url` or `trusted_origins`.
    pub fn is_trusted_origin(&self, url: &str) -> bool {
        let Some(candidate_origin) = origin_of(url) else {
            return false;
        };
        if Some(candidate_origin.as_str()) == origin_of(&self.base_url).as_deref() {
            return true;
        }
        self.trusted_origins
            .iter()
            .any(|allow| origin_of(allow).is_some_and(|origin| origin == candidate_origin))
    }
}

/// Extract `scheme://host[:port]` from a URL by hand (the only place we
/// need URL parsing, so `url::Url` isn't pulled in).
#[expect(clippy::string_slice)] // All offsets come from `find()` (UTF-8 boundary) or are the literal `+ 3` after the ASCII `"://"`.
fn origin_of(url: &str) -> Option<String> {
    let scheme_end = url.find("://")?;
    let scheme = &url[..scheme_end];
    if scheme.is_empty() {
        return None;
    }
    let rest = &url[scheme_end + 3..];
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host_with_port = &rest[..host_end];
    if host_with_port.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{host_with_port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_origin() {
        assert_eq!(
            origin_of("https://example.com/path?q=1").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            origin_of("http://localhost:3000/cb").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(origin_of("not-a-url").as_deref(), None);
        assert_eq!(origin_of("https://").as_deref(), None);
    }

    fn test_config(base: &str, trusted: Vec<&str>) -> AuthConfig {
        AuthConfig {
            cookie_signing_key: vec![0; 64],
            session_ttl: Duration::from_secs(60),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            base_url: base.into(),
            trusted_origins: trusted.into_iter().map(String::from).collect(),
            password_policy: credentials::PasswordPolicy::default(),
            providers: OAuthProviders::default(),
            trusted_proxies: Vec::new(),
        }
    }

    #[test]
    fn base_url_is_always_trusted() {
        let c = test_config("http://localhost:3000", vec![]);
        assert!(c.is_trusted_origin("http://localhost:3000/welcome"));
    }

    #[test]
    fn explicit_trusted_origins_match_on_origin_only() {
        let c = test_config("http://localhost:3000", vec!["https://app.example.com"]);
        assert!(c.is_trusted_origin("https://app.example.com/done?ok=1"));
    }

    #[test]
    fn rejects_origin_substring_match() {
        let c = test_config("http://localhost:3000", vec!["https://app.example.com"]);
        assert!(!c.is_trusted_origin("https://evil.app.example.com/x"));
        assert!(!c.is_trusted_origin("https://app.example.com.evil/x"));
        assert!(!c.is_trusted_origin("https://app.example/x"));
    }

    #[test]
    fn rejects_malformed_and_non_http_urls() {
        let c = test_config("http://localhost:3000", vec![]);
        assert!(!c.is_trusted_origin("javascript:alert(1)"));
        assert!(!c.is_trusted_origin("//evil.example/x"));
        assert!(!c.is_trusted_origin(""));
        assert!(!c.is_trusted_origin("not-a-url"));
    }

    #[test]
    fn rejects_origin_with_different_port() {
        let c = test_config("http://localhost:3000", vec![]);
        assert!(!c.is_trusted_origin("http://localhost:4000/x"));
    }

    #[test]
    fn rejects_origin_with_different_scheme() {
        let c = test_config("https://app.example.com", vec![]);
        assert!(!c.is_trusted_origin("http://app.example.com/x"));
    }
}
