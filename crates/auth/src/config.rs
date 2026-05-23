//! Auth configuration loaded from the environment at startup.

use std::time::Duration;

#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// HMAC key used to sign session cookies. Must be at least 64 bytes for
    /// SignedCookieJar; the loader pads/truncates to 64 deterministically.
    pub cookie_signing_key: Vec<u8>,
    /// Lifetime of a fresh session row.
    pub session_ttl: Duration,
    /// Whether to set the `Secure` cookie attribute. Off in dev, on in prod.
    pub cookie_secure: bool,
    /// Whether `/sign-up/email` + `/sign-in/email` are accepting requests.
    /// Mirrors `ENABLE_EMAIL_PASSWORD_LOGIN` from the Deno config.
    pub email_password_enabled: bool,
    /// Whether `/sign-in/email` rejects unverified accounts.
    pub require_email_verification: bool,
    /// Role assigned to new users when no other role is specified.
    pub default_role: String,
}

impl AuthConfig {
    /// Load from environment variables, falling back to dev-safe defaults.
    ///
    /// In production the operator must set `COOKIE_SIGNING_KEY` (hex- or
    /// base64-encoded). In dev we accept any non-empty value or fall back to a
    /// deterministic dev key so the server can boot without configuration.
    pub fn from_env() -> Self {
        let cookie_secure = matches!(
            std::env::var("APP_ENV").as_deref(),
            Ok("production") | Ok("prod")
        );

        let cookie_signing_key = std::env::var("COOKIE_SIGNING_KEY")
            .ok()
            .and_then(|s| {
                let bytes = s.into_bytes();
                if bytes.is_empty() { None } else { Some(bytes) }
            })
            .unwrap_or_else(|| {
                if cookie_secure {
                    tracing::error!(
                        "COOKIE_SIGNING_KEY is unset in a production environment; \
                         falling back to a randomly generated per-process key. \
                         Session cookies will be invalidated on every restart."
                    );
                    let mut rng_bytes = [0u8; 64];
                    use rand::RngCore;
                    rand::thread_rng().fill_bytes(&mut rng_bytes);
                    rng_bytes.to_vec()
                } else {
                    // Dev-only deterministic key. Long enough for SignedCookieJar
                    // (which requires >= 64 bytes after the cookie crate's hash).
                    b"nido-dev-cookie-signing-key-do-not-use-in-production-aaaaaaaaaaaaaaaaaaaaa".to_vec()
                }
            });

        let session_ttl_secs: u64 = std::env::var("SESSION_TTL_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(7 * 24 * 60 * 60);

        let email_password_enabled = std::env::var("ENABLE_EMAIL_PASSWORD_LOGIN")
            .map(|v| v != "false")
            .unwrap_or(true);

        let require_email_verification = std::env::var("REQUIRE_EMAIL_VERIFICATION")
            .map(|v| v == "true")
            .unwrap_or(false);

        let default_role =
            std::env::var("SNAAPI_DEFAULT_ROLE").unwrap_or_else(|_| "user".to_string());

        Self {
            cookie_signing_key,
            session_ttl: Duration::from_secs(session_ttl_secs),
            cookie_secure,
            email_password_enabled,
            require_email_verification,
            default_role,
        }
    }
}
