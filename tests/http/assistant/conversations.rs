use app::ai::AssistantAgent;
use app::models::User;
use laravel::ai::Agent;
use laravel::testing::prelude::*;

use super::{admin, key};

async fn start(app: &Application, user: &User, path: &str, message: &str) {
    app.post(path)
        .acting_as(user)
        .json(json!({ "message": message }))
        .await
        .assert_ok()
        .assert_header("content-type", "text/event-stream");
}

async fn ids() -> laravel::Result<Vec<String>> {
    laravel::db::table("agent_conversations")
        .select(["id"])
        .order_by(laravel::db::col("created_at").asc())
        .pluck(laravel::db::col("id"))
        .await
}

#[laravel::test]
async fn conversations_are_listed_loaded_and_deleted_only_by_their_owner(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let other = admin().await?;
    let chosen = key(Some(user.id), "Chosen", "openai", "sk-chosen-key", true, false).await?;
    let fake = AssistantAgent::fake().reply("Stored reply");

    app.post("/console/assistant/messages")
        .acting_as(&user)
        .json(json!({ "message": "First question", "key_id": chosen.id }))
        .await
        .assert_ok()
        .assert_see("event: text_delta");
    start(&app, &other, "/console/assistant/messages", "Other question").await;

    let conversations = ids().await?;
    assert_eq!(conversations.len(), 2);

    let page = app
        .get("/console/assistant")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    let listed = page.page().props["conversations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["keyId"], json!(chosen.id));
    let mine = listed[0]["id"].as_str().unwrap_or_default().to_string();
    let theirs = conversations
        .iter()
        .find(|id| **id != mine)
        .cloned()
        .unwrap_or_default();

    let loaded = app
        .get(format!("/console/assistant?conversation={mine}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(loaded.page().props["selectedConversationId"], json!(mine));
    let messages = loaded.page().props["conversation"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(messages.iter().any(|message| message["content"] == "First question"));
    assert!(messages.iter().any(|message| message["content"] == "Stored reply"));

    app.get(format!("/console/assistant?conversation={theirs}"))
        .acting_as(&user)
        .await
        .assert_status(404);

    app.post("/console/assistant/messages")
        .acting_as(&user)
        .json(json!({ "message": "Continue", "conversation_id": theirs }))
        .await
        .assert_status(404);

    app.post("/console/assistant/messages")
        .acting_as(&user)
        .json(json!({ "message": "Continue", "conversation_id": mine }))
        .await
        .assert_ok();
    assert_eq!(ids().await?.len(), 2);

    let meta: Vec<Option<String>> = laravel::db::table("agent_conversations")
        .select(["meta"])
        .filter(laravel::db::col("id").eq(mine.as_str()))
        .pluck(laravel::db::col("meta"))
        .await?;
    let meta: serde_json::Value = serde_json::from_str(meta[0].as_deref().unwrap_or("{}"))?;
    assert_eq!(meta["key_id"], json!(chosen.id));

    app.delete(format!("/console/assistant/conversations/{theirs}"))
        .acting_as(&user)
        .await
        .assert_status(404);

    app.delete(format!("/console/assistant/conversations/{mine}"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant");

    assert_eq!(ids().await?, vec![theirs]);
    fake.assert_prompted_times(3);

    Ok(())
}

#[laravel::test]
async fn only_operators_reach_the_assistant_routes(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let id = laravel::str::uuid7();
    let fake = AssistantAgent::fake().reply("Hello");

    app.get("/console/assistant").await.assert_redirect();
    app.get("/console/assistant").acting_as(&user).await.assert_status(403);
    app.get("/console/assistant/metrics").await.assert_redirect();
    app.get("/console/assistant/metrics")
        .acting_as(&user)
        .await
        .assert_status(403);

    for path in [
        "messages",
        "keys",
        "system-keys",
        &format!("conversations/{id}/stopped-runs"),
    ] {
        let path = format!("/console/assistant/{path}");
        app.post(&path)
            .json(json!({ "message": "Hi" }))
            .await
            .assert_status(401);
        app.post(&path)
            .acting_as(&user)
            .json(json!({ "message": "Hi" }))
            .await
            .assert_status(403);
    }

    for path in ["conversations", "keys", "system-keys"] {
        app.delete(format!("/console/assistant/{path}/{id}"))
            .acting_as(&user)
            .await
            .assert_status(403);
    }

    fake.assert_not_prompted();

    Ok(())
}

#[laravel::test]
async fn the_account_assistant_no_longer_exists(app: Application) -> laravel::Result<()> {
    let operator = admin().await?;
    let id = laravel::str::uuid7();

    app.get("/account/assistant")
        .acting_as(&operator)
        .await
        .assert_status(404);
    for path in ["messages", "keys"] {
        app.post(format!("/account/assistant/{path}"))
            .acting_as(&operator)
            .json(json!({ "message": "Hi" }))
            .await
            .assert_status(404);
    }
    for path in ["conversations", "keys"] {
        app.delete(format!("/account/assistant/{path}/{id}"))
            .acting_as(&operator)
            .await
            .assert_status(404);
    }

    Ok(())
}
