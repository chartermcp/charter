use std::str::FromStr;

use laravel::config::Section;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    Password,
    Sso,
}

impl FromStr for AuthMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "password" => Ok(Self::Password),
            "sso" => Ok(Self::Sso),
            other => Err(format!("unsupported CHARTER_AUTH_MODE `{other}`: use password or sso")),
        }
    }
}

impl AuthMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Sso => "sso",
        }
    }
}

#[derive(Debug, Clone, Section)]
pub struct Charter {
    /// Run pending migrations when the application boots.
    #[env("CHARTER_AUTO_MIGRATE", default = true)]
    pub auto_migrate: bool,

    /// 32-byte hex key signing access tokens. Falls back to a key derived from `APP_KEY`.
    #[env("CHARTER_TOKEN_KEY")]
    pub token_key: Option<String>,

    /// Lifetime of newly issued access tokens, in seconds.
    #[env("CHARTER_TOKEN_TTL", default = 2_592_000)]
    pub token_ttl: i64,

    /// How long a validated token stays in the cache before it is re-checked, in seconds.
    #[env("CHARTER_TOKEN_CACHE_TTL", default = 300)]
    pub token_cache_ttl: i64,

    /// How long this process trusts its snapshot of resources, fields and permissions, in seconds.
    #[env("CHARTER_REGISTRY_TTL", default = 30)]
    pub registry_ttl: i64,

    /// How long generated docs, OpenAPI, and llms.txt stay in the cache, in seconds. `0` disables it.
    #[env("CHARTER_DOCS_CACHE_TTL", default = 30)]
    pub docs_cache_ttl: i64,

    /// Days to keep finished webhook deliveries, expired or revoked tokens, and failed queue jobs.
    /// `0` keeps them forever.
    #[env("CHARTER_PRUNE_AFTER_DAYS", default = 30)]
    pub prune_after_days: u32,

    /// Hide `/openapi.json`, `/openapi.yaml`, and `/.well-known/api-catalog`.
    #[env("CHARTER_DISABLE_OPENAPI", default = false)]
    pub disable_openapi: bool,

    /// Hide `/docs` and `/docs/{resource}`.
    #[env("CHARTER_DISABLE_DOCS", default = false)]
    pub disable_docs: bool,

    /// Hide `/llms.txt`, `/llms-full.txt`, and Markdown twins of the docs pages.
    #[env("CHARTER_DISABLE_LLMS", default = false)]
    pub disable_llms: bool,

    /// Hide `/console` and all admin control panel routes.
    #[env("CHARTER_DISABLE_CONSOLE", default = false)]
    pub disable_console: bool,

    /// Allow reveal requests to return plaintext for sensitive fields.
    #[env("CHARTER_REVEAL_SECRETS", default = false)]
    pub reveal_secrets: bool,

    /// Absolute origin for the OpenAPI server URL and API catalog links.
    /// Falls back to the request origin when unset.
    #[env("CHARTER_BASE_URL")]
    pub base_url: Option<String>,

    /// Comma-separated IP addresses or networks of reverse proxies whose `X-Forwarded-*` headers
    /// are trusted. `*` trusts whichever proxy connects. Empty trusts none.
    #[env("CHARTER_TRUSTED_PROXIES", default = "")]
    pub trusted_proxies: String,

    /// Name of the operator admin role (registry tools, and later user management).
    #[env("CHARTER_ADMIN_ROLE", default = "admin")]
    pub admin_role: String,

    /// Allow self-registration via password signup or SSO first-login create.
    #[env("CHARTER_ALLOW_SIGNUP", default = false)]
    pub allow_signup: bool,

    /// Role name assigned to newly created users. When unset, no default role is attached.
    #[env("CHARTER_DEFAULT_ROLE")]
    pub default_role: Option<String>,

    /// How users authenticate: `password` (email/password) or `sso` (social providers).
    #[env("CHARTER_AUTH_MODE", default = "password")]
    pub auth_mode: String,

    /// Opaque license token generated like `APP_KEY`. Not used for encryption.
    #[env("CHARTER_LICENSE")]
    pub license: Option<String>,

    /// Turn Assistant off for every user. Overrides the operator's database toggle.
    #[env("CHARTER_DISABLE_AI", default = false)]
    pub disable_ai: bool,

    /// Use only provider credentials from the environment and ignore stored user and system keys.
    #[env("CHARTER_AI_KEY_OVERRIDE", default = false)]
    pub ai_key_override: bool,

    /// Comma-separated AI provider names withheld from Assistant, matched case-insensitively.
    #[env("CHARTER_AI_DISABLED_PROVIDERS", default = "")]
    pub ai_disabled_providers: String,

    /// The SDK reads this too, but only the variable itself shows that a deployment wants Ollama.
    #[env("OLLAMA_URL")]
    pub ollama_url: Option<String>,

    /// Supporting-site endpoint that reports whether `CHARTER_LICENSE` is valid for a host.
    #[env("CHARTER_LICENSE_VERIFY_URL", default = "https://chartermcp.com/api/licenses/verify")]
    pub license_verify_url: String,

    /// Replace the generated `/llms.txt` H1. Defaults to `APP_NAME`.
    #[env("CHARTER_LLMS_TITLE")]
    pub llms_title: Option<String>,

    /// Replace the generated `/llms.txt` blockquote summary.
    #[env("CHARTER_LLMS_SUMMARY")]
    pub llms_summary: Option<String>,

    /// Serve this file as `/llms.txt` instead of generating it.
    #[env("CHARTER_LLMS_PATH")]
    pub llms_path: Option<String>,

    /// Serve this file as `/llms-full.txt` instead of generating it.
    #[env("CHARTER_LLMS_FULL_PATH")]
    pub llms_full_path: Option<String>,
}

impl Charter {
    pub fn auth_mode(&self) -> laravel::Result<AuthMode> {
        self.auth_mode
            .parse()
            .map_err(|error: String| laravel::Error::msg(error))
    }

    pub fn allows_password_auth(&self) -> laravel::Result<bool> {
        Ok(self.auth_mode()? == AuthMode::Password)
    }

    pub fn allows_sso(&self) -> laravel::Result<bool> {
        Ok(self.auth_mode()? == AuthMode::Sso)
    }

    pub fn allows_signup(&self) -> bool {
        self.allow_signup
    }

    /// Entries of `CHARTER_TRUSTED_PROXIES`.
    pub fn trusted_proxies(&self) -> Vec<&str> {
        self.trusted_proxies
            .split(',')
            .map(str::trim)
            .filter(|proxy| !proxy.is_empty())
            .collect()
    }

    /// Provider names from `CHARTER_AI_DISABLED_PROVIDERS`, lowercased and trimmed.
    pub fn disabled_ai_providers(&self) -> Vec<String> {
        let mut names = self
            .ai_disabled_providers
            .split(',')
            .map(|name| name.trim().to_ascii_lowercase())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>();

        names.sort();
        names.dedup();
        names
    }

    pub fn is_ai_provider_disabled(&self, provider: &str) -> bool {
        let provider = provider.trim();

        self.ai_disabled_providers
            .split(',')
            .map(str::trim)
            .any(|name| !name.is_empty() && name.eq_ignore_ascii_case(provider))
    }

    /// Trimmed `OLLAMA_URL`, or `None` when unset or blank.
    pub fn ollama_url(&self) -> Option<&str> {
        self.ollama_url.as_deref().map(str::trim).filter(|url| !url.is_empty())
    }

    /// Trimmed `CHARTER_LICENSE`, or `None` when unset or blank.
    pub fn license_token(&self) -> Option<&str> {
        self.license.as_deref().map(str::trim).filter(|token| !token.is_empty())
    }

    /// Trimmed `CHARTER_DEFAULT_ROLE` name, or `None` when unset or blank.
    pub fn default_role_name(&self) -> Option<&str> {
        self.default_role
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    /// Trimmed `CHARTER_LLMS_TITLE`, or `None` when unset or blank.
    pub fn llms_title(&self) -> Option<&str> {
        trimmed(self.llms_title.as_deref())
    }

    /// Trimmed `CHARTER_LLMS_SUMMARY`, or `None` when unset or blank.
    pub fn llms_summary(&self) -> Option<&str> {
        trimmed(self.llms_summary.as_deref())
    }

    /// Trimmed `CHARTER_LLMS_PATH`, or `None` when unset or blank.
    pub fn llms_path(&self) -> Option<&str> {
        trimmed(self.llms_path.as_deref())
    }

    /// Trimmed `CHARTER_LLMS_FULL_PATH`, or `None` when unset or blank.
    pub fn llms_full_path(&self) -> Option<&str> {
        trimmed(self.llms_full_path.as_deref())
    }

    /// Roles that should be attached when a user is created without an explicit role list.
    ///
    /// # Errors
    ///
    /// Returns an error if `CHARTER_DEFAULT_ROLE` names a role that does not exist or the
    /// database lookup fails.
    pub async fn resolve_default_roles(&self) -> laravel::Result<Vec<crate::models::Role>> {
        let Some(raw) = self.default_role_name() else {
            return Ok(Vec::new());
        };

        let name = crate::support::names::normalize_identifier(raw);

        let Some(role) = crate::models::Role::find_live_by_name(&name).await? else {
            return Err(laravel::Error::msg(format!(
                "default role `{raw}` does not exist; create it or unset CHARTER_DEFAULT_ROLE"
            )));
        };

        Ok(vec![role])
    }
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}
