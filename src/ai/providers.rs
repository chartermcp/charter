//! Assistant providers and the credential chosen for one request.
//!
//! Stored keys replace only the API key on a clone of the configured provider, so base URLs,
//! model tiers and organization settings from the environment stay in effect.

use laravel::ai::ProviderTarget;
use laravel::config::ai::{Ai, ProviderConfig};
use laravel::str::Uuid;
use serde::Serialize;
use serde_json::Value;

use crate::ai::Identity;
use crate::config::charter::Charter;
use crate::models::{AiProviderKey, AiSetting};
use crate::support::auth_gates;

pub const NO_CREDENTIAL: &str =
    "No usable AI credential is available. Add a key or configure a provider API key in the environment.";

pub const NO_ENVIRONMENT_CREDENTIAL: &str = "CHARTER_AI_KEY_OVERRIDE is enabled, so stored keys are ignored, and the environment has no usable AI credential. Configure a provider API key in the environment.";

/// The message for an identity without any usable credential.
pub fn missing_credential() -> &'static str {
    if charter().ai_key_override {
        NO_ENVIRONMENT_CREDENTIAL
    } else {
        NO_CREDENTIAL
    }
}

const OLLAMA: &str = "ollama";

#[derive(Clone, Debug, Serialize)]
pub struct ProviderOption {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    User,
    System,
    Environment,
}

impl KeySource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
            Self::Environment => "environment",
        }
    }
}

#[derive(Debug)]
pub struct ResolvedProvider {
    pub provider: String,
    pub config: ProviderConfig,
    pub key_id: Option<Uuid>,
    pub key_name: Option<String>,
    pub source: KeySource,
}

impl ResolvedProvider {
    pub fn target(&self) -> ProviderTarget {
        ProviderTarget::from(self.config.clone()).with_name(self.provider.clone())
    }

    pub fn metadata(&self) -> Value {
        serde_json::json!({
            "key_id": self.key_id,
            "key_name": self.key_name,
            "provider": self.provider,
            "key_source": self.source.as_str(),
        })
    }

    /// The metadata stored with one run, which `conversations::stop_run` finds it by.
    pub fn run_metadata(&self, run_id: Uuid) -> Value {
        let mut metadata = self.metadata();
        metadata["run_id"] = run_id.to_string().into();
        metadata
    }
}

#[derive(Debug)]
pub struct ResolutionError {
    pub status: u16,
    pub message: String,
}

impl ResolutionError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Selection<'a> {
    pub key_id: Option<Uuid>,
    /// Use the environment credential even when a stored key is the provider's default.
    pub environment_only: bool,
    pub provider: Option<&'a str>,
    pub provider_required: bool,
    pub remembered_key_id: Option<Uuid>,
    pub remembered_provider: Option<&'a str>,
}

fn ai_config() -> Ai {
    laravel::config().section::<Ai>().clone()
}

fn charter() -> Charter {
    auth_gates::charter()
}

pub fn label(name: &str) -> String {
    match name {
        "anthropic" => "Anthropic".into(),
        "openai" => "OpenAI".into(),
        "gemini" => "Gemini".into(),
        "xai" => "xAI".into(),
        "ollama" => "Ollama".into(),
        "laravel-cloud" => "Laravel Cloud".into(),
        "eleven" => "ElevenLabs".into(),
        "typesafe" => "TypeSafe".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// Whether Assistant can chat with a provider. The SDK generates no text with ElevenLabs or
/// TypeSafe, and Assistant leaves out Laravel Cloud and failover lists.
fn supports_chat(config: &ProviderConfig) -> bool {
    !matches!(
        config,
        ProviderConfig::Failover(_)
            | ProviderConfig::LaravelCloud(_)
            | ProviderConfig::ElevenLabs(_)
            | ProviderConfig::TypeSafe(_)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatus {
    Offered,
    /// Withheld by `CHARTER_AI_DISABLED_PROVIDERS`.
    Disabled,
    Unsupported,
}

/// Whether Assistant offers a provider. An unsupported provider stays unsupported when the
/// deployment also disables it, because enabling it again would not help.
pub fn provider_status(name: &str) -> ProviderStatus {
    if !ai_config().provider(name).is_some_and(supports_chat) {
        ProviderStatus::Unsupported
    } else if charter().is_ai_provider_disabled(name) {
        ProviderStatus::Disabled
    } else {
        ProviderStatus::Offered
    }
}

/// Why Assistant does not offer a provider, or `None` when it does.
pub fn provider_rejection(name: &str) -> Option<String> {
    let label = label(name);

    match provider_status(name) {
        ProviderStatus::Offered => None,
        ProviderStatus::Disabled => Some(format!(
            "The {label} provider is disabled by CHARTER_AI_DISABLED_PROVIDERS."
        )),
        ProviderStatus::Unsupported => Some(format!("Assistant does not support the {label} provider.")),
    }
}

/// Providers Assistant offers for keys and chat.
pub fn key_providers() -> Vec<ProviderOption> {
    let charter = charter();

    ai_config()
        .providers
        .iter()
        .filter(|(name, config)| supports_chat(config) && !charter.is_ai_provider_disabled(name))
        .map(|(name, _)| ProviderOption {
            name: name.clone(),
            label: label(name),
        })
        .collect()
}

pub fn is_key_provider(name: &str) -> bool {
    provider_status(name) == ProviderStatus::Offered
}

/// Offered providers that can run on the environment alone.
pub fn environment_providers() -> Vec<ProviderOption> {
    key_providers()
        .into_iter()
        .filter(|provider| environment_usable(&provider.name))
        .collect()
}

fn environment_key(config: &ProviderConfig) -> Option<&str> {
    match config {
        ProviderConfig::Anthropic(config) => config.api_key.as_deref(),
        ProviderConfig::OpenAi(config) => config.api_key.as_deref(),
        ProviderConfig::Gemini(config) => config.api_key.as_deref(),
        ProviderConfig::Xai(config) => config.api_key.as_deref(),
        ProviderConfig::OpenAiCompatible(config) => config.api_key.as_deref(),
        _ => None,
    }
    .filter(|key| !key.trim().is_empty())
}

/// Whether a provider works without an API key. The SDK configures Ollama in every application, so
/// it counts only once the deployment asks for it with `OLLAMA_URL` or `AI_PROVIDER=ollama`.
fn runs_without_key(name: &str, config: &ProviderConfig) -> bool {
    if name == OLLAMA {
        return charter().ollama_url().is_some() || ai_config().default == OLLAMA;
    }

    matches!(config, ProviderConfig::OpenAiCompatible(_) | ProviderConfig::Custom(_))
}

/// Whether the environment supplies a usable credential for this provider.
pub fn environment_usable(name: &str) -> bool {
    ai_config()
        .provider(name)
        .is_some_and(|config| environment_key(config).is_some() || runs_without_key(name, config))
}

fn with_api_key(mut config: ProviderConfig, key: &str) -> ProviderConfig {
    let key = Some(key.to_owned());

    match &mut config {
        ProviderConfig::Anthropic(config) => config.api_key = key,
        ProviderConfig::OpenAi(config) => config.api_key = key,
        ProviderConfig::Gemini(config) => config.api_key = key,
        ProviderConfig::Xai(config) => config.api_key = key,
        ProviderConfig::OpenAiCompatible(config) => config.api_key = key,
        _ => {}
    }

    config
}

fn accepts_stored_key(config: &ProviderConfig) -> bool {
    !matches!(config, ProviderConfig::Failover(_) | ProviderConfig::Custom(_))
}

/// Stored keys `identity` may use: the system keys, and a signed-in user's own.
pub async fn visible_keys(identity: &Identity) -> laravel::Result<Vec<AiProviderKey>> {
    match identity {
        Identity::User(user) => AiProviderKey::visible_to(user).await,
        Identity::LocalCli => AiProviderKey::system_keys().await,
    }
}

/// A credential to choose from: a stored key, or a provider's key in the environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub key_id: Option<Uuid>,
    pub key_name: Option<String>,
    pub provider: String,
}

impl Credential {
    pub fn label(&self) -> String {
        let provider = label(&self.provider);

        match &self.key_name {
            Some(name) => format!("{name} ({provider})"),
            None => format!("{provider} from the environment"),
        }
    }

    pub fn selection(&self) -> Selection<'_> {
        Selection {
            key_id: self.key_id,
            environment_only: self.key_id.is_none(),
            provider: Some(&self.provider),
            provider_required: true,
            ..Selection::default()
        }
    }
}

/// Every credential `identity` can use right now.
pub async fn credentials(identity: &Identity) -> laravel::Result<Vec<Credential>> {
    let stored = visible_keys(identity)
        .await?
        .into_iter()
        .filter(|key| key_is_available(key, identity))
        .map(|key| Credential {
            key_id: Some(key.id),
            key_name: Some(key.name),
            provider: key.provider,
        });

    let environment = environment_providers().into_iter().map(|provider| Credential {
        key_id: None,
        key_name: None,
        provider: provider.name,
    });

    Ok(stored.chain(environment).collect())
}

pub fn key_is_available(key: &AiProviderKey, identity: &Identity) -> bool {
    let charter = charter();
    let owned = key.is_system() || key.user_id == identity.user_id();

    key.enabled
        && owned
        && !charter.ai_key_override
        && is_key_provider(&key.provider)
        && (key.provider == OLLAMA || key.secret().is_some_and(|secret| !secret.trim().is_empty()))
        && ai_config().provider(&key.provider).is_some_and(accepts_stored_key)
}

pub async fn assistant_block_reason() -> laravel::Result<Option<String>> {
    if charter().disable_ai {
        return Ok(Some("Assistant is disabled by CHARTER_DISABLE_AI.".into()));
    }

    if !AiSetting::is_enabled().await? {
        return Ok(Some("An operator turned Assistant off.".into()));
    }

    if key_providers().is_empty() {
        return Ok(Some("No AI provider is available.".into()));
    }

    Ok(None)
}

/// The SDK default provider, unless Assistant doesn't offer it.
fn default_provider() -> Option<String> {
    Some(ai_config().default).filter(|provider| is_key_provider(provider))
}

fn usable_key<'a>(keys: &'a [AiProviderKey], id: Uuid, identity: &Identity) -> Option<&'a AiProviderKey> {
    keys.iter().find(|key| key.id == id && key_is_available(key, identity))
}

fn default_key<'a>(
    keys: &'a [AiProviderKey],
    identity: &Identity,
    provider: &str,
    system: bool,
) -> Option<&'a AiProviderKey> {
    keys.iter().find(|key| {
        key.is_default
            && key.provider == provider
            && key.is_system() == system
            && (system || key.user_id == identity.user_id())
            && key_is_available(key, identity)
    })
}

fn from_stored(key: &AiProviderKey, config: &ProviderConfig) -> ResolvedProvider {
    let config = match key.secret().filter(|secret| !secret.trim().is_empty()) {
        Some(secret) => with_api_key(config.clone(), secret),
        None => config.clone(),
    };

    ResolvedProvider {
        provider: key.provider.clone(),
        config,
        key_id: Some(key.id),
        key_name: Some(key.name.clone()),
        source: if key.is_system() {
            KeySource::System
        } else {
            KeySource::User
        },
    }
}

fn from_environment(provider: &str, config: &ProviderConfig) -> Result<ResolvedProvider, ResolutionError> {
    if !environment_usable(provider) {
        return Err(ResolutionError::new(
            422,
            format!(
                "No usable credential is configured for {provider}. Add a key for this provider or set its environment API key."
            ),
        ));
    }

    Ok(ResolvedProvider {
        provider: provider.to_owned(),
        config: config.clone(),
        key_id: None,
        key_name: None,
        source: KeySource::Environment,
    })
}

fn has_automatic_credential(provider: &str, keys: &[AiProviderKey], identity: &Identity) -> bool {
    environment_usable(provider)
        || default_key(keys, identity, provider, false).is_some()
        || default_key(keys, identity, provider, true).is_some()
}

/// A key to use when nothing is marked as the default, preferring the caller's own.
fn any_key<'a>(keys: &'a [AiProviderKey], identity: &Identity, provider: Option<&str>) -> Option<&'a AiProviderKey> {
    keys.iter()
        .filter(|key| provider.is_none_or(|provider| key.provider == provider) && key_is_available(key, identity))
        .min_by_key(|key| key.is_system())
}

/// Pick the provider for a request that names neither a key nor a provider.
///
/// The SDK default is preferred when it can run. When it isn't offered or has no credential, use
/// another offered provider that has a user default, a system default, an environment credential,
/// or any other usable key.
fn automatic_provider(keys: &[AiProviderKey], identity: &Identity) -> Option<String> {
    let default = default_provider();

    if default
        .as_deref()
        .is_some_and(|provider| has_automatic_credential(provider, keys, identity))
    {
        return default;
    }

    let offered = key_providers();
    let stored_default = |system: bool| {
        offered
            .iter()
            .find(|provider| default_key(keys, identity, &provider.name, system).is_some())
            .map(|provider| provider.name.clone())
    };

    stored_default(false)
        .or_else(|| stored_default(true))
        .or_else(|| {
            offered
                .iter()
                .find(|provider| environment_usable(&provider.name))
                .map(|provider| provider.name.clone())
        })
        .or_else(|| any_key(keys, identity, None).map(|key| key.provider.clone()))
}

/// Choose the provider configuration for one Assistant request.
pub async fn resolve(identity: &Identity, selection: Selection<'_>) -> Result<ResolvedProvider, ResolutionError> {
    if let Some(reason) = assistant_block_reason()
        .await
        .map_err(|_| ResolutionError::new(500, "Assistant settings could not be read."))?
    {
        let status = if charter().disable_ai { 404 } else { 403 };
        return Err(ResolutionError::new(status, reason));
    }

    let charter = charter();
    let ai = ai_config();
    let keys = visible_keys(identity)
        .await
        .map_err(|_| ResolutionError::new(500, "Assistant keys could not be read."))?;

    if let Some(provider) = selection
        .provider
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        && selection.provider_required
        && let Some(reason) = provider_rejection(provider)
    {
        return Err(ResolutionError::new(422, reason));
    }

    let requested_key = if let Some(id) = selection.key_id {
        if charter.ai_key_override {
            return Err(ResolutionError::new(
                422,
                "Stored keys are ignored while CHARTER_AI_KEY_OVERRIDE is enabled.",
            ));
        }

        let Some(key) = keys.iter().find(|key| key.id == id) else {
            return Err(ResolutionError::new(404, "The selected key was not found."));
        };

        if let Some(reason) = provider_rejection(&key.provider) {
            return Err(ResolutionError::new(422, reason));
        }

        if !key_is_available(key, identity) {
            return Err(ResolutionError::new(422, "The selected key is not available."));
        }

        Some(key)
    } else {
        None
    };

    let mut provider = selection
        .provider
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        .filter(|provider| selection.provider_required || is_key_provider(provider))
        .map(str::to_owned);

    if let Some(key) = requested_key {
        if let Some(provider) = &provider
            && provider != &key.provider
        {
            return Err(ResolutionError::new(
                422,
                "The selected key belongs to a different provider.",
            ));
        }
        provider = Some(key.provider.clone());
    }

    let remembered_key = selection
        .remembered_key_id
        .filter(|_| requested_key.is_none() && selection.key_id.is_none())
        .and_then(|id| usable_key(&keys, id, identity))
        .filter(|key| provider.as_ref().is_none_or(|provider| provider == &key.provider));

    if provider.is_none() {
        provider = remembered_key
            .map(|key| key.provider.clone())
            .or_else(|| {
                selection
                    .remembered_provider
                    .filter(|provider| is_key_provider(provider))
                    .filter(|provider| {
                        has_automatic_credential(provider, &keys, identity)
                            || any_key(&keys, identity, Some(provider)).is_some()
                    })
                    .map(str::to_owned)
            })
            .or_else(|| automatic_provider(&keys, identity));
    }

    let Some(provider) = provider else {
        return Err(ResolutionError::new(422, missing_credential()));
    };

    let config = ai
        .provider(&provider)
        .ok_or_else(|| ResolutionError::new(422, format!("Assistant does not support the {provider} provider.")))?;

    if charter.ai_key_override {
        if !environment_usable(&provider) {
            return Err(ResolutionError::new(
                422,
                format!(
                    "CHARTER_AI_KEY_OVERRIDE is enabled, but the environment has no usable credential for {provider}."
                ),
            ));
        }

        return from_environment(&provider, config);
    }

    if selection.environment_only {
        return from_environment(&provider, config);
    }

    if let Some(key) = requested_key.or(remembered_key) {
        return Ok(from_stored(key, config));
    }

    if let Some(key) =
        default_key(&keys, identity, &provider, false).or_else(|| default_key(&keys, identity, &provider, true))
    {
        return Ok(from_stored(key, config));
    }

    if !selection.provider_required
        && !environment_usable(&provider)
        && let Some(key) = any_key(&keys, identity, Some(&provider))
    {
        return Ok(from_stored(key, config));
    }

    from_environment(&provider, config)
}

/// Whether `identity` has any credential that Assistant could use.
pub async fn has_usable_credential(identity: &Identity) -> laravel::Result<bool> {
    Ok(!credentials(identity).await?.is_empty())
}
