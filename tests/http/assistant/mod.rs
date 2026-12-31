mod conversations;
mod keys;
mod metrics;
mod provider;
mod resolution;
mod stopped_runs;
mod tools;
mod trail;

use app::models::{AiProviderKey, Role, User};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

pub async fn admin() -> laravel::Result<User> {
    let role = match Role::find_live_by_name("admin").await? {
        Some(role) => role,
        None => Role::factory().state(|role, _| role.name("admin")).create().await?,
    };
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    Ok(user)
}

pub async fn key(
    owner: Option<Uuid>,
    name: &str,
    provider: &str,
    secret: &str,
    enabled: bool,
    is_default: bool,
) -> laravel::Result<AiProviderKey> {
    let prefix = app::ai::keys::prefix(secret);

    create!(AiProviderKey {
        user_id: owner,
        name: name.to_string(),
        provider: provider.to_string(),
        encrypted_key: Some(secret.to_string()),
        key_prefix: prefix,
        enabled: enabled,
        is_default: is_default,
        created_by: owner,
    })
    .await
}

pub fn app_with(envs: &[(&'static str, &'static str)]) -> Application {
    app::testing::configure().with_envs(envs.iter().copied()).create()
}

pub async fn conversation_meta(app: &Application) -> laravel::Result<serde_json::Value> {
    let rows: Vec<Option<String>> = laravel::db::table("agent_conversations")
        .select(["meta"])
        .pluck(laravel::db::col("meta"))
        .await?;
    let _ = app;

    Ok(rows
        .into_iter()
        .flatten()
        .filter_map(|meta| serde_json::from_str(&meta).ok())
        .next_back()
        .unwrap_or(serde_json::Value::Null))
}
