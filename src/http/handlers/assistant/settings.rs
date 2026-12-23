use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use super::key_props;
use crate::ai::providers;
use crate::models::{AiProviderKey, AiSetting, User};
use crate::support::auth_gates;

#[laravel::input]
#[validate(authenticated)]
pub struct SettingsInput {
    pub enabled: bool,
}

#[laravel::query]
pub struct SettingsQuery {
    /// `personal` opens the personal key form.
    pub add: Option<String>,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<SettingsQuery>,
) -> laravel::Result<Page> {
    let charter = auth_gates::charter();
    let setting = AiSetting::current().await?;

    let system_keys = AiProviderKey::system_keys()
        .await?
        .iter()
        .map(key_props)
        .collect::<Vec<_>>();
    let personal_keys = AiProviderKey::owned_by(&user)
        .await?
        .iter()
        .map(key_props)
        .collect::<Vec<_>>();

    let environment = providers::key_providers()
        .into_iter()
        .map(|provider| {
            json!({
                "name": provider.name,
                "label": provider.label,
                "configured": providers::environment_usable(&provider.name),
            })
        })
        .collect::<Vec<_>>();

    Ok(inertia::render(
        "console/assistant/Settings",
        props! {
            enabled => setting.enabled,
            envDisabled => charter.disable_ai,
            envOverride => charter.ai_key_override,
            disabledProviders => charter.disabled_ai_providers(),
            providers => providers::key_providers(),
            systemKeys => system_keys,
            personalKeys => personal_keys,
            addPersonalKey => query.add.as_deref() == Some("personal"),
            environmentProviders => environment,
        },
    ))
}

pub async fn update(Valid(input): Valid<SettingsInput>) -> laravel::Result<Redirect> {
    if auth_gates::charter().disable_ai {
        return Err(laravel::abort_with(
            403,
            "Assistant is disabled by CHARTER_DISABLE_AI, so the toggle cannot be changed.",
        ));
    }

    AiSetting::set_enabled(input.enabled).await?;
    inertia::flash("status", "Assistant settings saved.")?;

    Ok(Redirect::to("/console/assistant/settings"))
}
