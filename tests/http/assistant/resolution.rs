use app::ai::providers::{NO_CREDENTIAL, NO_ENVIRONMENT_CREDENTIAL};
use app::ai::{AssistantAgent, Identity, conversations};
use app::models::{AiSetting, User};
use laravel::ai::Agent;
use laravel::http::client;
use laravel::testing::prelude::*;

use super::{admin, app_with, conversation_meta, key};

async fn send(app: &Application, user: &User, path: &str, body: serde_json::Value) -> laravel::testing::TestResponse {
    app.post(path).acting_as(user).json(body).await
}

#[laravel::test]
async fn user_default_precedes_system_default_and_environment(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let system = key(None, "System OpenAI", "openai", "sk-system-default", true, true).await?;
    let personal = key(Some(user.id), "Mine", "openai", "sk-user-default", true, true).await?;
    let fake = AssistantAgent::fake().reply("Hello");

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok()
        .assert_see("Hello");

    let meta = conversation_meta(&app).await?;
    assert_eq!(meta["key_id"], json!(personal.id));
    assert_eq!(meta["key_source"], "user");

    personal.delete().await?;
    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Again" }),
    )
    .await
    .assert_ok();

    let metas = conversation_key_ids().await?;
    assert!(metas.contains(&json!(system.id)));

    system.delete().await?;
    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Third" }),
    )
    .await
    .assert_ok();
    assert!(conversation_sources().await?.contains(&"environment".to_string()));

    fake.assert_prompted_times(3);
    fake.assert_prompted(|prompt| prompt.provider == "openai");

    Ok(())
}

#[laravel::test]
async fn choosing_the_deployment_credential_skips_default_stored_keys(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    key(None, "System", "openai", "sk-system-default", true, true).await?;
    let personal = key(Some(user.id), "Mine", "openai", "sk-user-default", true, true).await?;
    let http = client::fake().with("*", 401);
    let choice = json!({ "message": "Hi", "provider": "openai" });

    send(&app, &user, "/console/assistant/messages", choice.clone())
        .await
        .assert_ok();
    personal.delete().await?;
    send(&app, &user, "/console/assistant/messages", choice)
        .await
        .assert_ok();

    http.assert_sent_count(2);
    http.assert_sent(|request| request.has_header("authorization", "Bearer env-openai-key"));
    http.assert_not_sent(|request| !request.has_header("authorization", "Bearer env-openai-key"));

    Ok(())
}

#[laravel::test]
async fn a_conversation_can_move_from_a_stored_key_to_the_deployment_credential(
    app: Application,
) -> laravel::Result<()> {
    let user = admin().await?;
    let personal = key(Some(user.id), "Mine", "openai", "sk-user-default", true, true).await?;
    let _fake = AssistantAgent::fake().reply("Hello").reply("Hello again");

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();
    let before = chat_props(&app, &user, "/console/assistant").await?;
    let conversation = &before["conversations"][0];
    assert_eq!(conversation["keyId"], json!(personal.id));
    assert_eq!(conversation["keySource"], "user");

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Again", "provider": "openai", "conversation_id": conversation["id"] }),
    )
    .await
    .assert_ok();
    let after = chat_props(&app, &user, "/console/assistant").await?;
    assert_eq!(after["conversations"].as_array().map(Vec::len), Some(1));
    assert_eq!(after["conversations"][0]["keyId"], json!(null));
    assert_eq!(after["conversations"][0]["keySource"], "environment");
    assert_eq!(after["conversations"][0]["provider"], "openai");

    Ok(())
}

async fn conversation_rows() -> laravel::Result<Vec<serde_json::Value>> {
    let rows: Vec<Option<String>> = laravel::db::table("agent_conversations")
        .select(["meta"])
        .pluck(laravel::db::col("meta"))
        .await?;

    Ok(rows
        .into_iter()
        .flatten()
        .filter_map(|meta| serde_json::from_str(&meta).ok())
        .collect())
}

async fn conversation_key_ids() -> laravel::Result<Vec<serde_json::Value>> {
    Ok(conversation_rows()
        .await?
        .into_iter()
        .map(|meta| meta["key_id"].clone())
        .collect())
}

async fn conversation_sources() -> laravel::Result<Vec<String>> {
    Ok(conversation_rows()
        .await?
        .into_iter()
        .filter_map(|meta| meta["key_source"].as_str().map(str::to_owned))
        .collect())
}

#[laravel::test(app = cloud_default_app)]
async fn automatic_selection_uses_a_default_key_when_the_default_provider_has_no_credential(
    app: Application,
) -> laravel::Result<()> {
    let user = admin().await?;
    let system = key(
        None,
        "System Anthropic",
        "anthropic",
        "sk-ant-system-default",
        true,
        true,
    )
    .await?;
    let fake = AssistantAgent::fake().reply("Hello");

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();

    let meta = conversation_meta(&app).await?;
    assert_eq!(meta["key_id"], json!(system.id));
    assert_eq!(meta["provider"], "anthropic");

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "provider": "laravel-cloud" }),
    )
    .await
    .assert_status(422);

    fake.assert_prompted_times(1);

    Ok(())
}

#[laravel::test(app = cloud_default_app)]
async fn laravel_cloud_is_not_offered_or_usable(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let stored = key(Some(user.id), "Old Cloud", "laravel-cloud", "cloud-secret", true, true).await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let chat = app
        .get("/console/assistant")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    let props = &chat.page().props;
    assert_eq!(props["available"], false);
    assert_eq!(props["missingCredential"], true);
    assert_eq!(props["unavailableReason"], json!(null));
    assert_eq!(props["keys"], json!([]));
    assert!(!props["providers"].to_string().contains("laravel-cloud"));

    let settings = app
        .get("/console/assistant/settings")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    let props = &settings.page().props;
    assert!(!props["providers"].to_string().contains("laravel-cloud"));
    assert!(!props["environmentProviders"].to_string().contains("laravel-cloud"));
    assert_eq!(props["personalKeys"][0]["id"], json!(stored.id));
    assert_eq!(props["personalKeys"][0]["available"], false);
    assert_eq!(props["personalKeys"][0]["providerStatus"], "unsupported");

    app.post("/console/assistant/keys")
        .acting_as(&user)
        .json(json!({ "name": "New", "provider": "laravel-cloud", "key": "cloud-new" }))
        .await
        .assert_invalid(&["provider"]);
    app.patch(format!("/console/assistant/keys/{}", stored.id))
        .acting_as(&user)
        .json(json!({ "key": "cloud-replacement" }))
        .await
        .assert_invalid(&["provider"]);

    for body in [
        json!({ "message": "Hi", "provider": "laravel-cloud" }),
        json!({ "message": "Hi", "key_id": stored.id }),
    ] {
        send(&app, &user, "/console/assistant/messages", body)
            .await
            .assert_status(422);
    }
    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_status(422)
        .assert_see(NO_CREDENTIAL);

    fake.assert_not_prompted();
    app.assert_database_has("ai_provider_keys", json!({ "id": stored.id }))
        .await;

    Ok(())
}

#[laravel::test(app = cloud_default_with_anthropic_app)]
async fn a_laravel_cloud_default_falls_back_to_stored_defaults_then_the_environment(
    app: Application,
) -> laravel::Result<()> {
    let user = admin().await?;
    let personal = key(Some(user.id), "Mine", "openai", "sk-user-default", true, true).await?;
    let fake = AssistantAgent::fake().reply("Hello").reply("Hello");

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();
    fake.assert_prompted(|prompt| prompt.provider == "openai");

    personal.delete().await?;
    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();
    fake.assert_prompted(|prompt| prompt.provider == "anthropic");
    fake.assert_prompted_times(2);

    Ok(())
}

fn cloud_default_app() -> Application {
    app_with(&[
        ("AI_PROVIDER", "laravel-cloud"),
        ("OPENAI_API_KEY", ""),
        ("LARAVEL_CLOUD_MODEL_GATEWAY_API_KEY", "env-cloud-key"),
    ])
}

fn cloud_default_with_anthropic_app() -> Application {
    app_with(&[
        ("AI_PROVIDER", "laravel-cloud"),
        ("OPENAI_API_KEY", ""),
        ("ANTHROPIC_API_KEY", "env-anthropic-key"),
        ("LARAVEL_CLOUD_MODEL_GATEWAY_API_KEY", "env-cloud-key"),
    ])
}

#[laravel::test]
async fn selected_key_is_used_and_another_users_key_is_not_found(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let other = admin().await?;
    key(Some(user.id), "Default", "openai", "sk-user-default", true, true).await?;
    let chosen = key(Some(user.id), "Chosen", "openai", "sk-user-chosen", true, false).await?;
    let foreign = key(Some(other.id), "Theirs", "openai", "sk-other-secret", true, true).await?;
    let disabled = key(Some(user.id), "Off", "openai", "sk-user-disabled", false, false).await?;
    let fake = AssistantAgent::fake().reply("Hello");

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "key_id": chosen.id }),
    )
    .await
    .assert_ok();
    assert_eq!(conversation_meta(&app).await?["key_id"], json!(chosen.id));

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "key_id": foreign.id }),
    )
    .await
    .assert_status(404);

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "key_id": disabled.id }),
    )
    .await
    .assert_status(422);

    fake.assert_prompted_times(1);

    Ok(())
}

#[laravel::test(app = override_app)]
async fn key_override_uses_only_environment_credentials(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let stored = key(Some(user.id), "Mine", "openai", "sk-user-default", true, true).await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let page = app
        .get("/console/assistant")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(page.page().props["envOverride"], true);
    assert_eq!(page.page().props["missingCredential"], false);
    assert_eq!(page.page().props["keys"].as_array().map(Vec::len), Some(0));

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "provider": "openai" }),
    )
    .await
    .assert_ok();
    let meta = conversation_meta(&app).await?;
    assert_eq!(meta["key_source"], "environment");
    assert!(meta["key_id"].is_null());

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "key_id": stored.id }),
    )
    .await
    .assert_status(422);

    let response = send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "provider": "anthropic" }),
    )
    .await;
    response.assert_status(422).assert_see("CHARTER_AI_KEY_OVERRIDE");

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "provider": "ollama" }),
    )
    .await
    .assert_status(422);

    fake.assert_prompted_times(1);

    Ok(())
}

fn override_app() -> Application {
    app_with(&[("CHARTER_AI_KEY_OVERRIDE", "true")])
}

#[laravel::test(app = disabled_app)]
async fn environment_disable_turns_assistant_off_and_locks_the_toggle(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;
    let user = admin().await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let chat = app
        .get("/console/assistant")
        .acting_as(&operator)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(chat.page().props["available"], false);
    assert_eq!(chat.page().props["missingCredential"], false);
    assert_eq!(
        chat.page().props["unavailableReason"],
        "Assistant is disabled by CHARTER_DISABLE_AI."
    );
    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_status(404);

    let settings = app
        .get("/console/assistant/settings")
        .acting_as(&operator)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(settings.page().component, "console/assistant/Settings");
    assert_eq!(settings.page().props["envDisabled"], true);

    app.patch("/console/assistant/settings")
        .acting_as(&operator)
        .json(json!({ "enabled": false }))
        .await
        .assert_status(403);
    assert!(AiSetting::is_enabled().await?);

    fake.assert_not_prompted();

    Ok(())
}

#[laravel::test(app = disabled_app)]
async fn saved_conversations_can_be_read_and_deleted_while_assistant_is_disabled(
    app: Application,
) -> laravel::Result<()> {
    let user = admin().await?;
    let id = conversations::start(&Identity::from(&user), "Earlier question", &json!({})).await?;

    let page = app
        .get(format!("/console/assistant?conversation={id}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(page.page().props["selectedConversationId"], json!(id));

    app.delete(format!("/console/assistant/conversations/{id}"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant");
    app.assert_database_missing("agent_conversations", json!({ "id": id }))
        .await;

    Ok(())
}

fn disabled_app() -> Application {
    app_with(&[("CHARTER_DISABLE_AI", "true")])
}

#[laravel::test]
async fn database_toggle_rejects_assistant_and_operators_can_change_it(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;
    let user = admin().await?;
    let fake = AssistantAgent::fake().reply("Hello");

    app.patch("/console/assistant/settings")
        .acting_as(&operator)
        .json(json!({ "enabled": false }))
        .await
        .assert_redirect_to("/console/assistant/settings");
    assert!(!AiSetting::is_enabled().await?);

    let outsider = User::factory().create().await?;
    app.patch("/console/assistant/settings")
        .acting_as(&outsider)
        .json(json!({ "enabled": true }))
        .await
        .assert_status(403);

    let page = app
        .get("/console/assistant")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(page.page().props["available"], false);
    assert_eq!(
        page.page().props["unavailableReason"],
        "An operator turned Assistant off."
    );

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_status(403);
    fake.assert_not_prompted();

    app.patch("/console/assistant/settings")
        .acting_as(&operator)
        .json(json!({ "enabled": true }))
        .await
        .assert_redirect();
    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test(app = disabled_providers_app)]
async fn disabled_providers_are_absent_from_forms_and_selectors_and_rejected(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;
    let user = admin().await?;
    let stored = key(
        Some(user.id),
        "Old OpenAI",
        "openai",
        "sk-disabled-provider",
        true,
        true,
    )
    .await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let chat = app
        .get("/console/assistant")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    let props = &chat.page().props;
    let names = |value: &serde_json::Value| {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|provider| provider["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    assert!(!names(&props["providers"]).contains(&"openai".to_string()));
    assert!(!names(&props["providers"]).contains(&"eleven".to_string()));
    assert!(!names(&props["providers"]).contains(&"typesafe".to_string()));
    assert_eq!(props["keys"].as_array().map(Vec::len), Some(0));

    let settings = app
        .get("/console/assistant/settings")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    assert!(!names(&settings.page().props["providers"]).contains(&"openai".to_string()));
    assert_eq!(settings.page().props["disabledProviders"], json!(["gemini", "openai"]));
    let personal = settings.page().props["personalKeys"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(personal.len(), 1);
    assert_eq!(personal[0]["available"], false);
    assert_eq!(personal[0]["providerStatus"], "disabled");

    app.post("/console/assistant/keys")
        .acting_as(&user)
        .json(json!({ "name": "New", "provider": "openai", "key": "sk-new-openai" }))
        .await
        .assert_invalid(&["provider"]);

    app.patch(format!("/console/assistant/keys/{}", stored.id))
        .acting_as(&user)
        .json(json!({ "name": "Renamed" }))
        .await
        .assert_invalid(&["provider"]);

    app.post("/console/assistant/system-keys")
        .acting_as(&operator)
        .json(json!({ "name": "System", "provider": "OpenAI", "key": "sk-system" }))
        .await
        .assert_invalid(&["provider"]);

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "provider": "openai" }),
    )
    .await
    .assert_status(422);

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "key_id": stored.id }),
    )
    .await
    .assert_status(422);

    app.delete(format!("/console/assistant/keys/{}", stored.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant/settings");
    app.assert_database_missing("ai_provider_keys", json!({ "id": stored.id }))
        .await;

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();
    assert_ne!(conversation_meta(&app).await?["provider"], "openai");

    fake.assert_prompted_times(1);

    Ok(())
}

fn disabled_providers_app() -> Application {
    app_with(&[
        ("CHARTER_AI_DISABLED_PROVIDERS", " OpenAI, GEMINI "),
        ("ANTHROPIC_API_KEY", "env-anthropic-key"),
    ])
}

async fn chat_props(app: &Application, user: &User, path: &str) -> laravel::Result<serde_json::Value> {
    let response = app.get(path).acting_as(user).await.assert_ok().assert_inertia();

    Ok(serde_json::to_value(&response.page().props)?)
}

fn provider_names(props: &serde_json::Value) -> Vec<&str> {
    props["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|provider| provider["name"].as_str())
        .collect()
}

#[laravel::test(app = no_credential_app)]
async fn without_a_credential_past_conversations_open_but_take_no_reply(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let id = conversations::start(&Identity::from(&user), "Earlier question", &json!({})).await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let props = chat_props(&app, &user, &format!("/console/assistant?conversation={id}")).await?;
    assert_eq!(props["missingCredential"], true);
    assert_eq!(props["available"], false);
    assert_eq!(props["selectedConversationId"], json!(id));
    assert_eq!(props["conversations"].as_array().map(Vec::len), Some(1));
    assert!(provider_names(&props).is_empty());

    send(
        &app,
        &user,
        "/console/assistant/messages",
        json!({ "message": "Hi", "conversation_id": id }),
    )
    .await
    .assert_status(422)
    .assert_see(NO_CREDENTIAL);
    fake.assert_not_prompted();

    app.delete(format!("/console/assistant/conversations/{id}"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant");

    Ok(())
}

#[laravel::test(app = no_credential_app)]
async fn a_new_key_works_at_once_without_being_the_default(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let meta = json!({ "provider": "openai" });
    let id = conversations::start(&Identity::from(&user), "Earlier question", &meta).await?;
    let fake = AssistantAgent::fake().reply("Hello").reply("Hello again");

    app.post("/console/assistant/keys")
        .acting_as(&user)
        .json(json!({ "name": "Mine", "provider": "anthropic", "key": "sk-ant-mine" }))
        .await
        .assert_redirect_to("/console/assistant/settings");
    let props = chat_props(&app, &user, "/console/assistant").await?;
    assert_eq!(props["available"], true);
    assert_eq!(props["providers"], json!([]));

    for body in [
        json!({ "message": "Hi" }),
        json!({ "message": "Hi", "conversation_id": id }),
    ] {
        send(&app, &user, "/console/assistant/messages", body).await.assert_ok();
    }
    fake.assert_prompted_times(2);
    fake.assert_prompted(|prompt| prompt.provider == "anthropic");

    Ok(())
}

fn no_credential_app() -> Application {
    app_with(&[("OPENAI_API_KEY", "")])
}

#[laravel::test(app = override_without_environment_app)]
async fn key_override_without_an_environment_credential_ignores_stored_keys(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    key(Some(user.id), "Mine", "openai", "sk-user-default", true, true).await?;
    key(Some(user.id), "Local", "ollama", "", true, true).await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let props = chat_props(&app, &user, "/console/assistant").await?;
    assert_eq!(props["missingCredential"], true);
    assert_eq!(props["envOverride"], true);

    send(&app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_status(422)
        .assert_see(NO_ENVIRONMENT_CREDENTIAL);
    fake.assert_not_prompted();

    Ok(())
}

fn override_without_environment_app() -> Application {
    app_with(&[("CHARTER_AI_KEY_OVERRIDE", "true"), ("OPENAI_API_KEY", "")])
}

#[laravel::test(app = no_credential_app)]
async fn ollama_counts_once_a_key_is_saved_for_it(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    assert_eq!(
        chat_props(&app, &user, "/console/assistant").await?["missingCredential"],
        true
    );

    app.post("/console/assistant/keys")
        .acting_as(&user)
        .json(json!({ "name": "Local", "provider": "ollama", "key": "" }))
        .await
        .assert_redirect_to("/console/assistant/settings");
    let props = chat_props(&app, &user, "/console/assistant").await?;
    assert_eq!(props["available"], true);
    assert_eq!(props["keys"][0]["provider"], "ollama");

    Ok(())
}

#[laravel::test(app = ollama_url_app)]
async fn an_ollama_url_offers_ollama(app: Application) -> laravel::Result<()> {
    ollama_is_the_only_provider(&app).await
}

#[laravel::test(app = ollama_default_app)]
async fn ollama_as_the_default_provider_offers_ollama(app: Application) -> laravel::Result<()> {
    ollama_is_the_only_provider(&app).await
}

async fn ollama_is_the_only_provider(app: &Application) -> laravel::Result<()> {
    let user = admin().await?;
    let fake = AssistantAgent::fake().reply("Hello");

    let props = chat_props(app, &user, "/console/assistant").await?;
    assert_eq!(props["available"], true);
    assert_eq!(provider_names(&props), ["ollama"]);

    send(app, &user, "/console/assistant/messages", json!({ "message": "Hi" }))
        .await
        .assert_ok();
    fake.assert_prompted(|prompt| prompt.provider == "ollama");

    Ok(())
}

fn ollama_url_app() -> Application {
    app_with(&[("OPENAI_API_KEY", ""), ("OLLAMA_URL", "http://localhost:11434/v1")])
}

fn ollama_default_app() -> Application {
    app_with(&[("OPENAI_API_KEY", ""), ("AI_PROVIDER", "ollama")])
}

#[laravel::test(app = non_chat_providers_app)]
async fn providers_that_cannot_chat_are_rejected_and_their_keys_can_be_deleted(
    app: Application,
) -> laravel::Result<()> {
    let user = admin().await?;
    let fake = AssistantAgent::fake().reply("Hello");
    assert_eq!(
        provider_names(&chat_props(&app, &user, "/console/assistant").await?),
        ["openai"]
    );

    for provider in ["eleven", "typesafe"] {
        let stored = key(Some(user.id), provider, provider, "stored-secret", true, true).await?;
        let path = format!("/console/assistant/keys/{}", stored.id);

        let settings = chat_props(&app, &user, "/console/assistant/settings").await?;
        assert!(!provider_names(&settings).contains(&provider));
        assert_eq!(settings["personalKeys"][0]["available"], false);
        assert_eq!(settings["personalKeys"][0]["providerStatus"], "unsupported");

        app.post("/console/assistant/keys")
            .acting_as(&user)
            .json(json!({ "name": "New", "provider": provider, "key": "new-secret" }))
            .await
            .assert_invalid(&["provider"]);
        app.patch(&path)
            .acting_as(&user)
            .json(json!({ "name": "Renamed" }))
            .await
            .assert_invalid(&["provider"]);
        for body in [
            json!({ "message": "Hi", "provider": provider }),
            json!({ "message": "Hi", "key_id": stored.id }),
        ] {
            send(&app, &user, "/console/assistant/messages", body)
                .await
                .assert_status(422)
                .assert_see("Assistant does not support");
        }

        app.delete(&path).acting_as(&user).await.assert_redirect();
        app.assert_model_missing(&stored).await;
    }
    fake.assert_not_prompted();

    Ok(())
}

fn non_chat_providers_app() -> Application {
    app_with(&[
        ("CHARTER_AI_DISABLED_PROVIDERS", "typesafe"),
        ("ELEVENLABS_API_KEY", "env-eleven-key"),
        ("TYPESAFE_API_KEY", "env-typesafe-key"),
    ])
}

#[laravel::test]
async fn the_add_link_opens_the_personal_key_form(app: Application) -> laravel::Result<()> {
    let user = admin().await?;

    for (path, open) in [
        ("/console/assistant/settings?add=personal", true),
        ("/console/assistant/settings", false),
    ] {
        assert_eq!(chat_props(&app, &user, path).await?["addPersonalKey"], open);
    }

    Ok(())
}
