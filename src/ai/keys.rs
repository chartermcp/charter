//! Creating and changing stored Assistant keys.

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::validation::Sometimes;

use crate::ai::providers;
use crate::models::{AiProviderKey, User};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    User(Uuid),
    System,
}

impl Owner {
    fn user_id(self) -> Option<Uuid> {
        match self {
            Self::User(id) => Some(id),
            Self::System => None,
        }
    }
}

pub struct NewKey {
    pub name: String,
    pub provider: String,
    pub key: String,
    pub enabled: bool,
    pub is_default: bool,
}

impl std::fmt::Debug for NewKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewKey")
            .field("name", &self.name)
            .field("provider", &self.provider)
            .field("key", &"[redacted]")
            .field("enabled", &self.enabled)
            .field("is_default", &self.is_default)
            .finish()
    }
}

pub struct KeyChanges {
    pub name: Sometimes<String>,
    pub provider: Sometimes<String>,
    pub key: Sometimes<Option<String>>,
    pub enabled: Sometimes<bool>,
    pub is_default: Sometimes<bool>,
}

impl std::fmt::Debug for KeyChanges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyChanges")
            .field("name", &self.name)
            .field("provider", &self.provider)
            .field("key", &self.key.present().map(|_| "[redacted]"))
            .field("enabled", &self.enabled)
            .field("is_default", &self.is_default)
            .finish()
    }
}

#[derive(Debug)]
pub struct KeyError {
    pub field: &'static str,
    pub message: String,
}

impl KeyError {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

type KeyResult<T> = Result<T, KeyFailure>;

#[derive(Debug)]
pub enum KeyFailure {
    Invalid(KeyError),
    Other(laravel::Error),
}

impl From<laravel::Error> for KeyFailure {
    fn from(error: laravel::Error) -> Self {
        Self::Other(error)
    }
}

impl From<KeyError> for KeyFailure {
    fn from(error: KeyError) -> Self {
        Self::Invalid(error)
    }
}

pub fn prefix(secret: &str) -> Option<String> {
    let secret = secret.trim();

    if secret.is_empty() {
        return None;
    }

    let visible: String = if secret.chars().count() > 8 {
        secret.chars().take(4).collect()
    } else {
        String::new()
    };

    Some(format!("{visible}…"))
}

fn validate_name(name: &str) -> Result<String, KeyError> {
    let name = name.trim();

    if name.is_empty() {
        return Err(KeyError::new("name", "Enter a name for the key."));
    }

    if name.chars().count() > 100 {
        return Err(KeyError::new("name", "The name cannot exceed 100 characters."));
    }

    Ok(name.to_owned())
}

fn validate_provider(provider: &str) -> Result<String, KeyError> {
    let provider = provider.trim();

    if provider.is_empty() {
        return Err(KeyError::new("provider", "Choose a provider."));
    }

    if let Some(reason) = providers::provider_rejection(provider) {
        return Err(KeyError::new("provider", reason));
    }

    Ok(provider.to_owned())
}

fn validate_secret(secret: Option<&str>, provider: &str, required: bool) -> Result<Option<String>, KeyError> {
    let secret = secret.map(str::trim).filter(|secret| !secret.is_empty());

    match secret {
        Some(secret) if secret.chars().count() > 4096 => {
            Err(KeyError::new("key", "The key cannot exceed 4096 characters."))
        }
        Some(secret) => Ok(Some(secret.to_owned())),
        None if required && provider != "ollama" => Err(KeyError::new("key", "Enter the API key.")),
        None => Ok(None),
    }
}

async fn owned_keys(owner: Owner) -> laravel::Result<Vec<AiProviderKey>> {
    match owner {
        Owner::User(user_id) => {
            AiProviderKey::query()
                .filter(AiProviderKey::user_id.eq(user_id))
                .get()
                .await
        }
        Owner::System => AiProviderKey::system_keys().await,
    }
}

async fn ensure_name_available(owner: Owner, name: &str, except: Option<Uuid>) -> KeyResult<()> {
    let taken = owned_keys(owner)
        .await?
        .iter()
        .any(|key| key.name == name && Some(key.id) != except);

    if taken {
        return Err(KeyError::new("name", "A key with this name already exists.").into());
    }

    Ok(())
}

async fn clear_other_defaults(owner: Owner, provider: &str, except: Option<Uuid>) -> laravel::Result<()> {
    for mut key in owned_keys(owner).await? {
        if key.provider == provider && key.is_default && Some(key.id) != except {
            update!(key {
                is_default: false,
                updated_at: laravel::now(),
            })
            .await?;
        }
    }

    Ok(())
}

pub async fn create_key(owner: Owner, actor: &User, input: NewKey) -> KeyResult<AiProviderKey> {
    let name = validate_name(&input.name)?;
    let provider = validate_provider(&input.provider)?;
    let secret = validate_secret(Some(&input.key), &provider, true)?;

    ensure_name_available(owner, &name, None).await?;

    let key_prefix = secret.as_deref().and_then(prefix);
    let is_default = input.is_default && input.enabled;

    let created = db::transaction(async |_| {
        if is_default {
            clear_other_defaults(owner, &provider, None).await?;
        }

        create!(AiProviderKey {
            user_id: owner.user_id(),
            name: name,
            provider: provider,
            encrypted_key: secret,
            key_prefix: key_prefix,
            enabled: input.enabled,
            is_default: is_default,
            created_by: Some(actor.id),
        })
        .await
    })
    .await?;

    Ok(created)
}

pub async fn update_key(mut key: AiProviderKey, owner: Owner, changes: KeyChanges) -> KeyResult<AiProviderKey> {
    if let Some(reason) = providers::provider_rejection(&key.provider) {
        return Err(KeyError::new("provider", format!("{reason} This key can only be deleted.")).into());
    }

    let name = match changes.name {
        Sometimes::Present(name) => validate_name(&name)?,
        Sometimes::Missing => key.name.clone(),
    };
    let provider = match changes.provider {
        Sometimes::Present(provider) => validate_provider(&provider)?,
        Sometimes::Missing => validate_provider(&key.provider)?,
    };
    let enabled = match changes.enabled {
        Sometimes::Present(enabled) => enabled,
        Sometimes::Missing => key.enabled,
    };
    let mut is_default = match changes.is_default {
        Sometimes::Present(is_default) => is_default,
        Sometimes::Missing => key.is_default,
    };

    if !enabled {
        is_default = false;
    }

    let replacement = match &changes.key {
        Sometimes::Present(secret) => validate_secret(secret.as_deref(), &provider, false)?,
        Sometimes::Missing => None,
    };

    if replacement.is_none() && key.secret().is_none() && provider != "ollama" {
        return Err(KeyError::new("key", "Enter the API key.").into());
    }

    ensure_name_available(owner, &name, Some(key.id)).await?;

    db::transaction(async |_| {
        if is_default && enabled {
            clear_other_defaults(owner, &provider, Some(key.id)).await?;
        }

        match replacement {
            Some(secret) => {
                let key_prefix = prefix(&secret);
                update!(key {
                    name: name,
                    provider: provider,
                    encrypted_key: Some(secret),
                    key_prefix: key_prefix,
                    enabled: enabled,
                    is_default: is_default,
                    updated_at: laravel::now(),
                })
                .await?;
            }
            None => {
                update!(key {
                    name: name,
                    provider: provider,
                    enabled: enabled,
                    is_default: is_default,
                    updated_at: laravel::now(),
                })
                .await?;
            }
        }

        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(key)
}

pub async fn delete_key(key: AiProviderKey) -> laravel::Result<()> {
    key.delete().await
}

pub async fn find_owned(id: Uuid, owner: Owner) -> laravel::Result<Option<AiProviderKey>> {
    let key = AiProviderKey::query().filter(AiProviderKey::id.eq(id)).first().await?;

    Ok(key.filter(|key| key.user_id == owner.user_id()))
}
