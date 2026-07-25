//! Social-login providers we support and the per-provider URL config.
//!
//! The canonical `OAuthProviders` / `Provider` / `ProviderConfig` definitions
//! live here (US-003, D2) and are carried on
//! [`AuthConfig`](super::super::config::AuthConfig). They are re-exported from
//! the crate root so `api` can `pub use server::{OAuthProviders, Provider,
//! ProviderConfig}`, and consumed directly by the OAuth flow
//! ([`super::flow`]).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Google,
    Github,
}

impl Provider {
    pub fn from_path(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "google" => Some(Self::Google),
            "github" => Some(Self::Github),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Github => "github",
        }
    }
}

/// Per-provider URLs + credentials.
///
/// `auth_url`/`token_url`/`userinfo_url` are fully overridable from the
/// environment so we never hard-bake a real `IdP` URL into the binary —
/// operators can point at staging or, in tests, at a wiremock listener.
#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_url: String,
    pub token_url: String,
    pub userinfo_url: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct OAuthProviders {
    pub google: Option<ProviderConfig>,
    pub github: Option<ProviderConfig>,
}

impl OAuthProviders {
    /// Loads each provider's config from environment variables. A provider is
    /// considered enabled iff both `AUTH_{NAME}_CLIENT_ID` and
    /// `AUTH_{NAME}_CLIENT_SECRET` are set.
    ///
    /// Defaults match Better Auth's published URLs but every endpoint can be
    /// overridden via `AUTH_{NAME}_AUTH_URL`, `AUTH_{NAME}_TOKEN_URL`,
    /// `AUTH_{NAME}_USERINFO_URL`.
    pub fn from_env() -> Self {
        Self {
            google: env_config(Provider::Google),
            github: env_config(Provider::Github),
        }
    }

    pub const fn get(&self, provider: Provider) -> Option<&ProviderConfig> {
        match provider {
            Provider::Google => self.google.as_ref(),
            Provider::Github => self.github.as_ref(),
        }
    }
}

fn env_config(provider: Provider) -> Option<ProviderConfig> {
    let env_prefix = match provider {
        Provider::Google => "GOOGLE",
        Provider::Github => "GITHUB",
    };
    let client_id = std::env::var(format!("AUTH_{env_prefix}_CLIENT_ID")).ok()?;
    let client_secret = std::env::var(format!("AUTH_{env_prefix}_CLIENT_SECRET")).ok()?;
    let (auth_url, token_url, userinfo_url, scopes) = defaults(provider);
    Some(ProviderConfig {
        client_id,
        client_secret,
        auth_url: std::env::var(format!("AUTH_{env_prefix}_AUTH_URL")).unwrap_or(auth_url),
        token_url: std::env::var(format!("AUTH_{env_prefix}_TOKEN_URL")).unwrap_or(token_url),
        userinfo_url: std::env::var(format!("AUTH_{env_prefix}_USERINFO_URL"))
            .unwrap_or(userinfo_url),
        scopes,
    })
}

fn defaults(provider: Provider) -> (String, String, String, Vec<String>) {
    match provider {
        Provider::Google => (
            "https://accounts.google.com/o/oauth2/v2/auth".into(),
            "https://oauth2.googleapis.com/token".into(),
            "https://openidconnect.googleapis.com/v1/userinfo".into(),
            vec!["openid".into(), "email".into(), "profile".into()],
        ),
        Provider::Github => (
            "https://github.com/login/oauth/authorize".into(),
            "https://github.com/login/oauth/access_token".into(),
            "https://api.github.com/user".into(),
            vec!["read:user".into(), "user:email".into()],
        ),
    }
}
