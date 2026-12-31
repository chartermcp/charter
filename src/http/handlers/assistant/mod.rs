//! Assistant chat, conversations, settings and key management for the console.

pub mod conversations;
pub mod keys;
pub mod messages;
pub mod metrics;
pub mod settings;
pub mod stopped_runs;
pub mod system_keys;

use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::ai::providers::ProviderStatus;
use crate::ai::{Identity, conversations as stored_conversations, providers};
use crate::models::{AiProviderKey, User};
use crate::support::auth_gates;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyProps {
    pub id: Uuid,
    pub name: String,
    pub provider: String,
    pub key_prefix: Option<String>,
    pub scope: &'static str,
    pub enabled: bool,
    pub is_default: bool,
    pub available: bool,
    pub provider_status: ProviderStatus,
    pub created_at: String,
}

pub fn key_props(key: &AiProviderKey) -> KeyProps {
    let provider_status = providers::provider_status(&key.provider);
    let available = key.enabled && provider_status == ProviderStatus::Offered && !auth_gates::charter().ai_key_override;

    KeyProps {
        id: key.id,
        name: key.name.clone(),
        provider: key.provider.clone(),
        key_prefix: key.key_prefix.clone(),
        scope: if key.is_system() { "system" } else { "user" },
        enabled: key.enabled,
        is_default: key.is_default,
        available,
        provider_status,
        created_at: key.created_at.to_string(),
    }
}

#[laravel::query]
pub struct ChatQuery {
    pub conversation: Option<String>,
}

pub fn hide_when_env_disabled() -> laravel::Result<()> {
    if auth_gates::charter().disable_ai {
        return Err(laravel::abort(404));
    }

    Ok(())
}

pub async fn index(Authenticated(user): Authenticated<User>, Query(query): Query<ChatQuery>) -> laravel::Result<Page> {
    let charter = auth_gates::charter();
    let identity = Identity::from(&user);
    let unavailable_reason = providers::assistant_block_reason().await?;
    let missing_credential = unavailable_reason.is_none() && !providers::has_usable_credential(&identity).await?;

    let keys = providers::visible_keys(&identity)
        .await?
        .iter()
        .filter(|key| providers::key_is_available(key, &identity))
        .map(key_props)
        .collect::<Vec<_>>();

    let conversation = match query.conversation.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => Some(
            stored_conversations::find(&identity, id)
                .await?
                .ok_or_else(|| laravel::abort(404))?,
        ),
        None => None,
    };

    Ok(inertia::render(
        "console/assistant/Index",
        props! {
            available => unavailable_reason.is_none() && !missing_credential,
            missingCredential => missing_credential,
            unavailableReason => unavailable_reason,
            envOverride => charter.ai_key_override,
            providers => providers::environment_providers(),
            keys => keys,
            conversations => stored_conversations::list(&identity).await?,
            selectedConversationId => conversation.as_ref().map(|conversation| conversation.id.clone()),
            conversation => conversation,
            streamUrl => "/console/assistant/messages",
            conversationDeleteUrl => "/console/assistant/conversations",
            settingsUrl => "/console/assistant/settings",
            isOperator => true,
        },
    ))
}
