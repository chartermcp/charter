use app::models::{AiProviderKey, LedgerEntry, User};
use laravel::testing::prelude::*;

use super::{admin, key};

#[laravel::test]
async fn operators_manage_only_their_own_personal_keys(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let other = admin().await?;
    let foreign = key(Some(other.id), "Theirs", "openai", "sk-other-secret", true, false).await?;
    let system = key(None, "System", "openai", "sk-system-secret", true, false).await?;

    app.post("/console/assistant/keys")
        .acting_as(&user)
        .json(json!({
            "name": "Prod OpenAI",
            "provider": "openai",
            "key": "sk-personal-secret-value",
            "enabled": true,
            "is_default": true,
        }))
        .await
        .assert_redirect_to("/console/assistant/settings");

    let created = AiProviderKey::query()
        .filter(AiProviderKey::user_id.eq(user.id))
        .first_or_fail()
        .await?;
    assert_eq!(created.name, "Prod OpenAI");
    assert_eq!(created.secret(), Some("sk-personal-secret-value"));
    assert!(created.is_default);

    let stored: Vec<String> = laravel::db::table("ai_provider_keys")
        .select(["encrypted_key"])
        .filter(laravel::db::col("id").eq(created.id))
        .pluck(laravel::db::col("encrypted_key"))
        .await?;
    assert!(stored.iter().all(|value| !value.contains("sk-personal-secret-value")));

    app.post("/console/assistant/keys")
        .acting_as(&user)
        .json(json!({ "name": "Prod OpenAI", "provider": "openai", "key": "sk-duplicate" }))
        .await
        .assert_invalid(&["name"]);

    app.post("/console/assistant/keys")
        .acting_as(&other)
        .json(json!({ "name": "Prod OpenAI", "provider": "openai", "key": "sk-other-duplicate" }))
        .await
        .assert_redirect();

    app.patch(format!("/console/assistant/keys/{}", created.id))
        .acting_as(&user)
        .json(json!({ "name": "Renamed", "key": "" }))
        .await
        .assert_redirect_to("/console/assistant/settings");

    let renamed = AiProviderKey::query()
        .filter(AiProviderKey::id.eq(created.id))
        .first_or_fail()
        .await?;
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(renamed.secret(), Some("sk-personal-secret-value"));

    app.patch(format!("/console/assistant/keys/{}", created.id))
        .acting_as(&user)
        .json(json!({ "key": "sk-replacement-secret" }))
        .await
        .assert_redirect();
    let replaced = AiProviderKey::query()
        .filter(AiProviderKey::id.eq(created.id))
        .first_or_fail()
        .await?;
    assert_eq!(replaced.secret(), Some("sk-replacement-secret"));

    app.patch(format!("/console/assistant/keys/{}", created.id))
        .acting_as(&user)
        .json(json!({ "enabled": false }))
        .await
        .assert_redirect();
    let disabled = AiProviderKey::query()
        .filter(AiProviderKey::id.eq(created.id))
        .first_or_fail()
        .await?;
    assert!(!disabled.enabled);
    assert!(!disabled.is_default);

    for id in [foreign.id, system.id] {
        app.patch(format!("/console/assistant/keys/{id}"))
            .acting_as(&user)
            .json(json!({ "name": "Taken over" }))
            .await
            .assert_status(404);
        app.delete(format!("/console/assistant/keys/{id}"))
            .acting_as(&user)
            .await
            .assert_status(404);
    }

    app.delete(format!("/console/assistant/keys/{}", created.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant/settings");
    app.assert_model_missing(&created).await;
    app.assert_model_exists(&foreign).await;
    app.assert_model_exists(&system).await;

    app.post("/console/assistant/keys")
        .json(json!({ "name": "Guest", "provider": "openai", "key": "sk-guest" }))
        .await
        .assert_status(401);

    Ok(())
}

#[laravel::test]
async fn only_operators_manage_system_keys_and_defaults_are_unique(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;
    let user = User::factory().create().await?;
    let personal = key(
        Some(operator.id),
        "Personal",
        "openai",
        "sk-operator-personal",
        true,
        false,
    )
    .await?;

    app.post("/console/assistant/system-keys")
        .acting_as(&user)
        .json(json!({ "name": "Shared", "provider": "openai", "key": "sk-shared" }))
        .await
        .assert_status(403);

    app.get("/console/assistant/settings")
        .acting_as(&user)
        .await
        .assert_status(403);

    app.post("/console/assistant/system-keys")
        .acting_as(&operator)
        .json(json!({ "name": "Shared", "provider": "openai", "key": "sk-shared-one", "is_default": true }))
        .await
        .assert_redirect_to("/console/assistant/settings");
    app.post("/console/assistant/system-keys")
        .acting_as(&operator)
        .json(json!({ "name": "Shared", "provider": "openai", "key": "sk-shared-dup" }))
        .await
        .assert_invalid(&["name"]);
    app.post("/console/assistant/system-keys")
        .acting_as(&operator)
        .json(json!({ "name": "Backup", "provider": "openai", "key": "sk-shared-two", "is_default": true }))
        .await
        .assert_redirect();

    let system = AiProviderKey::system_keys().await?;
    assert_eq!(system.len(), 2);
    assert_eq!(system.iter().filter(|key| key.is_default).count(), 1);
    assert!(system.iter().any(|key| key.name == "Backup" && key.is_default));

    let backup = system.iter().find(|key| key.name == "Backup").cloned();
    let backup = backup.ok_or_else(|| laravel::Error::msg("backup key missing"))?;

    app.patch(format!("/console/assistant/system-keys/{}", personal.id))
        .acting_as(&operator)
        .json(json!({ "name": "Changed" }))
        .await
        .assert_status(404);

    app.post("/console/assistant/keys")
        .acting_as(&operator)
        .json(json!({ "name": "Operator key", "provider": "anthropic", "key": "sk-ant-operator" }))
        .await
        .assert_redirect_to("/console/assistant/settings");

    app.delete(format!("/console/assistant/system-keys/{}", backup.id))
        .acting_as(&operator)
        .await
        .assert_redirect_to("/console/assistant/settings");
    app.assert_model_missing(&backup).await;

    let settings = app
        .get("/console/assistant/settings")
        .acting_as(&operator)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(settings.page().component, "console/assistant/Settings");
    assert_eq!(settings.page().props["systemKeys"].as_array().map(Vec::len), Some(1));
    assert_eq!(settings.page().props["personalKeys"].as_array().map(Vec::len), Some(2));

    Ok(())
}

#[laravel::test]
async fn secrets_never_reach_pages_or_the_ledger(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;
    let secret = "sk-super-secret-ledger-value";

    app.post("/console/assistant/system-keys")
        .acting_as(&operator)
        .json(json!({ "name": "Ledger key", "provider": "openai", "key": secret }))
        .await
        .assert_redirect();

    let created = AiProviderKey::query()
        .filter(AiProviderKey::name.eq("Ledger key"))
        .first_or_fail()
        .await?;

    app.patch(format!("/console/assistant/system-keys/{}", created.id))
        .acting_as(&operator)
        .json(json!({ "key": "sk-rotated-secret-ledger-value" }))
        .await
        .assert_redirect();

    for path in ["/console/assistant/settings", "/console/assistant"] {
        app.get(path)
            .acting_as(&operator)
            .await
            .assert_ok()
            .assert_dont_see(secret)
            .assert_dont_see("sk-rotated-secret-ledger-value")
            .assert_dont_see("encrypted_key")
            .assert_dont_see("encryptedKey");
    }

    let serialized = serde_json::to_string(&created)?;
    assert!(!serialized.contains(secret));
    assert!(!serialized.contains("encrypted_key"));

    app.delete(format!("/console/assistant/system-keys/{}", created.id))
        .acting_as(&operator)
        .await
        .assert_redirect();

    let entries = LedgerEntry::query()
        .filter(LedgerEntry::action.is_in(vec![
            "ai_provider_key.created".to_string(),
            "ai_provider_key.updated".to_string(),
            "ai_provider_key.deleted".to_string(),
        ]))
        .get()
        .await?;
    let actions = entries.iter().map(|entry| entry.action.as_str()).collect::<Vec<_>>();
    assert!(actions.contains(&"ai_provider_key.created"));
    assert!(actions.contains(&"ai_provider_key.updated"));
    assert!(actions.contains(&"ai_provider_key.deleted"));

    let ledger = serde_json::to_string(&entries)?;
    assert!(!ledger.contains(secret));
    assert!(!ledger.contains("sk-rotated-secret-ledger-value"));
    assert!(ledger.contains("[redacted]") || !ledger.contains("encrypted_key"));
    for entry in &entries {
        if let Some(changes) = entry
            .data
            .get("changes")
            .and_then(|changes| changes.get("encrypted_key"))
        {
            assert_eq!(changes["old"], "[redacted]");
            assert_eq!(changes["new"], "[redacted]");
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_chat_page_uses_the_agreed_component_and_props(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;

    let response = app
        .get("/console/assistant")
        .acting_as(&operator)
        .await
        .assert_ok()
        .assert_inertia();
    let page = response.page();
    assert_eq!(page.component, "console/assistant/Index");

    for name in [
        "available",
        "missingCredential",
        "unavailableReason",
        "envOverride",
        "providers",
        "keys",
        "conversations",
        "conversation",
        "selectedConversationId",
    ] {
        assert!(page.props.get(name).is_some(), "missing prop {name}");
    }

    assert_eq!(page.props["streamUrl"], "/console/assistant/messages");
    assert_eq!(page.props["conversationDeleteUrl"], "/console/assistant/conversations");
    assert_eq!(page.props["settingsUrl"], "/console/assistant/settings");
    assert_eq!(page.props["isOperator"], true);

    Ok(())
}
