//! Auth configuration loaded from the environment at startup: cookie signing
//! key, session TTL, password policy, email-login toggles, and OAuth
//! provider config, plus the [`RuntimeProfile`] that decides whether the
//! built-in development secrets may be used at all.

use std::time::Duration;

use axum_extra::extract::cookie::Key;
use base64::Engine as _;
use rand::Rng as _;

use crate::services::auth::oauth::{OAuthProviders, Provider};

#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// HMAC key used to sign session cookies. `from_env` rejects anything
    /// shorter than [`MIN_COOKIE_SIGNING_KEY_BYTES`]; it is never padded or
    /// truncated.
    pub cookie_signing_key: Vec<u8>,
    /// 32-byte key for PASETO v4.local access tokens. Derived from the cookie
    /// key when `TOKEN_SIGNING_KEY` is unset.
    pub token_signing_key: [u8; 32],
    /// Lifetime of a fresh session row.
    pub session_ttl: Duration,
    /// Lifetime of a fresh PASETO access token.
    pub access_token_ttl: Duration,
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
    pub password_policy: super::credentials::PasswordPolicy,
    /// Per-provider OAuth client config (Google, GitHub, ...).
    pub providers: OAuthProviders,
    /// Peer IPs whose `X-Forwarded-For`/`X-Real-Ip` headers are honored;
    /// empty means trust none.
    pub trusted_proxies: Vec<std::net::IpAddr>,
}

/// What the operator said this deployment is, read from `APP_ENV`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppEnv {
    /// `production`, `prod`.
    Production,
    /// `development`, `dev`, `local`.
    Development,
    /// `test`, `testing`, `ci`.
    Test,
    /// Unset, or a value none of the others recognize.
    #[default]
    Unspecified,
}

impl AppEnv {
    /// Read `APP_ENV`. An unrecognized value is [`AppEnv::Unspecified`]
    /// rather than an error, so a typo never silently means "development".
    #[must_use]
    pub fn from_env() -> Self {
        Self::parse(std::env::var("APP_ENV").ok().as_deref())
    }

    /// Pure so it's unit-testable without mutating process env, which the
    /// test suite can't safely do (tests run in parallel).
    fn parse(raw: Option<&str>) -> Self {
        let Some(raw) = raw else {
            return Self::Unspecified;
        };
        match raw.trim().to_ascii_lowercase().as_str() {
            "production" | "prod" => Self::Production,
            "development" | "dev" | "local" => Self::Development,
            "test" | "testing" | "ci" => Self::Test,
            _ => Self::Unspecified,
        }
    }
}

/// Where this process believes it is running: what the operator declared, and
/// whether it bound an address only this machine can reach.
#[derive(Debug, Clone, Copy)]
pub struct RuntimeProfile {
    /// The declared environment.
    pub app_env: AppEnv,
    /// Whether the server's bind address is loopback-only.
    pub loopback_bind: bool,
}

impl RuntimeProfile {
    /// Take the environment from `APP_ENV`.
    #[must_use]
    pub fn from_env(loopback_bind: bool) -> Self {
        Self {
            app_env: AppEnv::from_env(),
            loopback_bind,
        }
    }

    /// Like [`RuntimeProfile::from_env`], but a `declared` environment other
    /// than [`AppEnv::Unspecified`] wins over `APP_ENV` — that's how
    /// `charter dev` says "this is a development run" without the operator
    /// having to set the variable.
    #[must_use]
    pub fn resolve(declared: AppEnv, loopback_bind: bool) -> Self {
        match declared {
            AppEnv::Unspecified => Self::from_env(loopback_bind),
            AppEnv::Production | AppEnv::Development | AppEnv::Test => Self {
                app_env: declared,
                loopback_bind,
            },
        }
    }

    /// Whether `APP_ENV` names a production environment.
    #[must_use]
    pub const fn is_production(self) -> bool {
        matches!(self.app_env, AppEnv::Production)
    }

    /// Built-in dev secrets are allowed only on a bind nobody else can reach.
    ///
    /// Neither `APP_ENV=development` nor `APP_ENV=test` is enough on its own:
    /// the signing key is published in this repository, so on a public address
    /// anyone who reads it can forge a session cookie for any user. The test
    /// harness always binds loopback, so it loses nothing.
    const fn allows_builtin_secrets(self) -> bool {
        match self.app_env {
            AppEnv::Development | AppEnv::Test | AppEnv::Unspecified => self.loopback_bind,
            AppEnv::Production => false,
        }
    }
}

/// Bytes `Key::from` (used to build the signed-cookie key) requires; a
/// shorter key panics there instead of failing config validation up front.
const MIN_COOKIE_SIGNING_KEY_BYTES: usize = 64;

/// Dev-only deterministic signing key, kept at least
/// [`MIN_COOKIE_SIGNING_KEY_BYTES`] long.
const DEV_COOKIE_SIGNING_KEY: &[u8] =
    b"charter-dev-cookie-signing-key-do-not-use-in-production-aaaaaaaaaaaaaaaaaaaaa";

/// A fresh `COOKIE_SIGNING_KEY` value.
///
/// 64 random bytes in base64, the same shape `openssl rand -base64 64` prints.
/// Lives beside the validator so a generated key is always one
/// [`AuthConfig::from_env`] accepts.
#[must_use]
pub fn generate_cookie_signing_key() -> String {
    let mut bytes = [0u8; MIN_COOKIE_SIGNING_KEY_BYTES];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Public URL used when `CHARTER_BASE_URL` is unset. Matches `serve`/`dev`
/// default bind port so OAuth `redirect_uri` hits this process.
const DEFAULT_BASE_URL: &str = "http://localhost:3000";

/// Session lifetime when `SESSION_TTL_SECONDS` is unset.
const DEFAULT_SESSION_TTL_SECONDS: u64 = 7 * 24 * 60 * 60;

/// Access-token lifetime when `ACCESS_TOKEN_TTL_SECONDS` is unset.
const DEFAULT_ACCESS_TOKEN_TTL_SECONDS: u64 = super::access_token::DEFAULT_ACCESS_TOKEN_TTL_SECS;

/// Role assigned to new users when `CHARTER_DEFAULT_ROLE` is unset.
const DEFAULT_ROLE: &str = "user";

/// Resolve `CHARTER_BASE_URL`, falling back to [`DEFAULT_BASE_URL`] when the
/// var is unset. Pure so it's unit-testable without mutating process env,
/// which the test suite can't safely do (tests run in parallel).
fn resolve_base_url(raw: Result<String, std::env::VarError>) -> String {
    raw.unwrap_or_else(|_| DEFAULT_BASE_URL.to_owned())
}

/// Failures loading [`AuthConfig`] from the environment.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AuthConfigError {
    /// Anything that might be a real deployment must set its own key: the
    /// built-in one is published in this repository, so whoever holds it can
    /// forge a session cookie for any user.
    #[error(
        "refusing to start with the built-in development cookie signing key, which is \
         published in Charter's source: set COOKIE_SIGNING_KEY (generate one with \
         `openssl rand -base64 64`), or bind a loopback address (--host 127.0.0.1) \
         with APP_ENV=development if this really is a local machine"
    )]
    MissingSigningKey,

    /// `axum_extra`'s `Key::from` panics on a short key; catching it here
    /// turns that panic into a startup error with an actionable message.
    #[error(
        "COOKIE_SIGNING_KEY is {len} bytes but must be at least \
         {MIN_COOKIE_SIGNING_KEY_BYTES}; generate one with, e.g., `openssl rand -base64 64`"
    )]
    CookieSigningKeyTooShort { len: usize },

    /// PASETO v4.local requires exactly 32 bytes after base64 decode.
    #[error(
        "TOKEN_SIGNING_KEY must decode to exactly 32 bytes (got {len}); \
         generate one with, e.g., `openssl rand -base64 32`"
    )]
    TokenSigningKeyInvalid { len: usize },
}

/// Resolve the 32-byte access-token key. Prefer an explicit `TOKEN_SIGNING_KEY`
/// (raw 32 bytes or standard/base64url 32-byte payload); otherwise derive from
/// the cookie signing key so existing deployments keep working.
fn resolve_token_signing_key(
    raw: Option<String>,
    cookie_signing_key: &[u8],
) -> Result<[u8; 32], AuthConfigError> {
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return Ok(super::access_token::derive_token_key(cookie_signing_key));
    };
    if raw.len() == 32 {
        let mut key = [0u8; 32];
        key.copy_from_slice(raw.as_bytes());
        return Ok(key);
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(raw.as_bytes())
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(raw.as_bytes()))
        .map_err(|_| AuthConfigError::TokenSigningKeyInvalid { len: raw.len() })?;
    if decoded.len() != 32 {
        return Err(AuthConfigError::TokenSigningKeyInvalid { len: decoded.len() });
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&decoded);
    Ok(key)
}

/// Resolve the signing key from the raw `COOKIE_SIGNING_KEY` value (`None`
/// covers both an unset and an empty-string var). Pure so it's unit-testable
/// without mutating process env, which the test suite can't safely do (tests
/// run in parallel and would race each other).
fn resolve_cookie_signing_key(
    raw: Option<String>,
    allow_builtin: bool,
) -> Result<Vec<u8>, AuthConfigError> {
    let bytes = raw.map(String::into_bytes).filter(|b| !b.is_empty());
    match bytes {
        Some(bytes) if bytes.len() < MIN_COOKIE_SIGNING_KEY_BYTES => {
            Err(AuthConfigError::CookieSigningKeyTooShort { len: bytes.len() })
        }
        Some(bytes) => Ok(bytes),
        None if allow_builtin => Ok(DEV_COOKIE_SIGNING_KEY.to_vec()),
        None => Err(AuthConfigError::MissingSigningKey),
    }
}

impl AuthConfig {
    /// Load from environment variables, falling back to dev-safe defaults
    /// only where `profile` says a built-in secret is acceptable.
    ///
    /// # Errors
    /// Refuses to start rather than run with a weak, missing, or publicly known
    /// signing key: see [`AuthConfigError`].
    pub(crate) fn from_env(profile: RuntimeProfile) -> Result<Self, AuthConfigError> {
        let allow_builtin = profile.allows_builtin_secrets();
        // On any bind but loopback the cookie can cross a network, so it needs
        // `Secure` (and HSTS with it) whatever the operator called the
        // environment — `charter setup`'s template says `development` and is
        // routinely put behind TLS with a real key.
        let cookie_secure = !profile.loopback_bind || !allow_builtin;

        let cookie_signing_key =
            resolve_cookie_signing_key(std::env::var("COOKIE_SIGNING_KEY").ok(), allow_builtin)?;

        let session_ttl_secs: u64 = std::env::var("SESSION_TTL_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_SESSION_TTL_SECONDS);

        let access_token_ttl_secs: u64 = std::env::var("ACCESS_TOKEN_TTL_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_ACCESS_TOKEN_TTL_SECONDS);

        let token_signing_key = resolve_token_signing_key(
            std::env::var("TOKEN_SIGNING_KEY").ok(),
            &cookie_signing_key,
        )?;

        let email_password_enabled =
            std::env::var("ENABLE_EMAIL_PASSWORD_LOGIN").map_or(true, |v| v != "false");

        let require_email_verification =
            std::env::var("REQUIRE_EMAIL_VERIFICATION").is_ok_and(|v| v == "true");

        let default_role =
            std::env::var("CHARTER_DEFAULT_ROLE").unwrap_or_else(|_| DEFAULT_ROLE.to_owned());

        let base_url = resolve_base_url(std::env::var("CHARTER_BASE_URL"));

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

        Ok(Self {
            cookie_signing_key,
            token_signing_key,
            session_ttl: Duration::from_secs(session_ttl_secs),
            access_token_ttl: Duration::from_secs(access_token_ttl_secs),
            cookie_secure,
            email_password_enabled,
            require_email_verification,
            default_role,
            base_url,
            trusted_origins,
            password_policy: super::credentials::PasswordPolicy::from_env(),
            providers: OAuthProviders::from_env(),
            trusted_proxies,
        })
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

    fn profile(app_env: AppEnv, loopback_bind: bool) -> RuntimeProfile {
        RuntimeProfile {
            app_env,
            loopback_bind,
        }
    }

    #[test]
    fn app_env_parses_every_recognized_spelling() {
        assert_eq!(AppEnv::parse(Some("production")), AppEnv::Production);
        assert_eq!(AppEnv::parse(Some("PROD")), AppEnv::Production);
        assert_eq!(AppEnv::parse(Some(" dev ")), AppEnv::Development);
        assert_eq!(AppEnv::parse(Some("development")), AppEnv::Development);
        assert_eq!(AppEnv::parse(Some("local")), AppEnv::Development);
        assert_eq!(AppEnv::parse(Some("test")), AppEnv::Test);
        assert_eq!(AppEnv::parse(Some("testing")), AppEnv::Test);
        assert_eq!(AppEnv::parse(Some("ci")), AppEnv::Test);
    }

    #[test]
    fn an_unset_or_unknown_app_env_is_unspecified() {
        assert_eq!(AppEnv::parse(None), AppEnv::Unspecified);
        assert_eq!(AppEnv::parse(Some("staging")), AppEnv::Unspecified);
        assert_eq!(AppEnv::parse(Some("")), AppEnv::Unspecified);
    }

    #[test]
    fn an_explicit_environment_wins_over_the_variable() {
        let resolved = RuntimeProfile::resolve(AppEnv::Development, false);
        assert_eq!(resolved.app_env, AppEnv::Development);
        assert!(!resolved.loopback_bind);
    }

    #[test]
    fn the_builtin_key_is_refused_on_a_public_bind_with_no_declared_environment() {
        let err = resolve_cookie_signing_key(
            None,
            profile(AppEnv::Unspecified, false).allows_builtin_secrets(),
        )
        .unwrap_err();
        assert!(matches!(err, AuthConfigError::MissingSigningKey));
    }

    #[test]
    fn the_builtin_key_is_allowed_for_a_development_environment_on_loopback() {
        let key = resolve_cookie_signing_key(
            None,
            profile(AppEnv::Development, true).allows_builtin_secrets(),
        )
        .expect("dev key resolves");
        assert_eq!(key, DEV_COOKIE_SIGNING_KEY);
    }

    /// The key is published, so calling the environment "development" cannot
    /// make it safe on an address other machines can reach.
    #[test]
    fn the_builtin_key_is_refused_for_a_development_environment_on_a_public_bind() {
        let err = resolve_cookie_signing_key(
            None,
            profile(AppEnv::Development, false).allows_builtin_secrets(),
        )
        .unwrap_err();
        assert!(matches!(err, AuthConfigError::MissingSigningKey));
    }

    #[test]
    fn the_builtin_key_is_allowed_on_a_loopback_bind_with_no_declared_environment() {
        let key = resolve_cookie_signing_key(
            None,
            profile(AppEnv::Unspecified, true).allows_builtin_secrets(),
        )
        .expect("dev key resolves");
        assert_eq!(key, DEV_COOKIE_SIGNING_KEY);
    }

    #[test]
    fn production_always_requires_its_own_key_even_on_loopback() {
        for loopback in [false, true] {
            let err = resolve_cookie_signing_key(
                None,
                profile(AppEnv::Production, loopback).allows_builtin_secrets(),
            )
            .unwrap_err();
            assert!(matches!(err, AuthConfigError::MissingSigningKey));
        }
    }

    #[test]
    fn an_empty_variable_counts_as_unset() {
        let err = resolve_cookie_signing_key(
            Some(String::new()),
            profile(AppEnv::Unspecified, false).allows_builtin_secrets(),
        )
        .unwrap_err();
        assert!(matches!(err, AuthConfigError::MissingSigningKey));
    }

    /// `Secure` follows the bind, not the declared environment: a cookie that
    /// can cross a network needs it even when the operator said "development".
    #[test]
    fn cookies_are_secure_on_every_bind_but_loopback() {
        let cases = [
            (AppEnv::Production, false, true),
            (AppEnv::Production, true, true),
            (AppEnv::Development, false, true),
            (AppEnv::Development, true, false),
            (AppEnv::Test, false, true),
            (AppEnv::Test, true, false),
            (AppEnv::Unspecified, false, true),
            (AppEnv::Unspecified, true, false),
        ];
        for (app_env, loopback, want_secure) in cases {
            let profile = profile(app_env, loopback);
            let allow_builtin = profile.allows_builtin_secrets();
            assert_eq!(
                !profile.loopback_bind || !allow_builtin,
                want_secure,
                "{app_env:?} loopback={loopback}"
            );
        }
    }

    /// The built-in key is only ever handed to a process bound where nothing
    /// else can reach it, in every environment — `APP_ENV=test` on a public
    /// address is still a published key on a reachable port.
    #[test]
    fn the_builtin_key_is_never_allowed_on_a_public_bind() {
        for app_env in [
            AppEnv::Production,
            AppEnv::Development,
            AppEnv::Test,
            AppEnv::Unspecified,
        ] {
            let err =
                resolve_cookie_signing_key(None, profile(app_env, false).allows_builtin_secrets())
                    .unwrap_err();
            assert!(
                matches!(err, AuthConfigError::MissingSigningKey),
                "{app_env:?}"
            );
        }
    }

    #[test]
    fn rejects_a_key_shorter_than_the_minimum_in_every_environment() {
        let short = "a".repeat(MIN_COOKIE_SIGNING_KEY_BYTES - 1);
        for allow_builtin in [false, true] {
            let err = resolve_cookie_signing_key(Some(short.clone()), allow_builtin).unwrap_err();
            assert!(matches!(
                err,
                AuthConfigError::CookieSigningKeyTooShort { len } if len == short.len()
            ));
        }
    }

    #[test]
    fn accepts_an_explicit_key_at_or_above_the_minimum() {
        let exact = "k".repeat(MIN_COOKIE_SIGNING_KEY_BYTES);
        let key = resolve_cookie_signing_key(Some(exact.clone()), false).expect("key accepted");
        assert_eq!(key, exact.into_bytes());

        let longer = "k".repeat(MIN_COOKIE_SIGNING_KEY_BYTES + 16);
        let key = resolve_cookie_signing_key(Some(longer.clone()), false).expect("key accepted");
        assert_eq!(key, longer.into_bytes());
    }

    #[test]
    fn a_generated_signing_key_is_long_enough_to_be_accepted_and_fresh_each_time() {
        let first = generate_cookie_signing_key();
        let second = generate_cookie_signing_key();
        assert!(first.len() >= MIN_COOKIE_SIGNING_KEY_BYTES);
        assert_ne!(first, second);
        let key = resolve_cookie_signing_key(Some(first.clone()), false).expect("key accepted");
        assert_eq!(key, first.into_bytes());
    }

    #[test]
    fn unset_base_url_falls_back_to_localhost_3000() {
        assert_eq!(
            resolve_base_url(Err(std::env::VarError::NotPresent)),
            "http://localhost:3000"
        );
    }

    fn test_config(base: &str, trusted: Vec<&str>) -> AuthConfig {
        let cookie_signing_key = vec![0; 64];
        let token_signing_key = super::super::access_token::derive_token_key(&cookie_signing_key);
        AuthConfig {
            cookie_signing_key,
            token_signing_key,
            session_ttl: Duration::from_secs(60),
            access_token_ttl: Duration::from_secs(900),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            base_url: base.into(),
            trusted_origins: trusted.into_iter().map(String::from).collect(),
            password_policy: super::super::credentials::PasswordPolicy::default(),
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
