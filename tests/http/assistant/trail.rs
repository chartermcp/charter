use app::ai::AssistantAgent;
use app::models::User;
use laravel::ai::{Agent, Reply};
use laravel::db::{self, col};
use laravel::testing::prelude::*;
use serde_json::Value;

use super::admin;

async fn send(app: &Application, user: &User, body: Value) -> laravel::testing::TestResponse {
    let response = app.post("/console/assistant/messages").acting_as(user).json(body).await;
    response.assert_ok();
    response
}

async fn conversation_id() -> laravel::Result<String> {
    let ids: Vec<String> = db::table("agent_conversations").select(["id"]).pluck(col("id")).await?;

    ids.into_iter()
        .next()
        .ok_or_else(|| laravel::Error::msg("no conversation was stored"))
}

async fn messages(app: &Application, user: &User) -> laravel::Result<Vec<Value>> {
    let page = app
        .get(format!("/console/assistant?conversation={}", conversation_id().await?))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();

    Ok(page.page().props["conversation"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

async fn delete_messages(role: &str) -> laravel::Result<()> {
    db::table("agent_conversation_messages")
        .filter(col("role").eq(role))
        .delete()
        .await?;

    Ok(())
}

fn script() -> Vec<Reply> {
    vec![
        Reply::call("list_resources", json!({})).with_reasoning("I should list the resources."),
        Reply::call("list_records", json!({ "resource": "missing" })),
        Reply::text("There are no resources."),
    ]
}

#[laravel::test]
async fn a_reopened_conversation_redraws_each_run_as_one_message(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().script(script()).reply("Nothing else.");

    send(&app, &user, json!({ "message": "What is here?" })).await;
    let id = conversation_id().await?;
    send(
        &app,
        &user,
        json!({ "message": "Anything else?", "conversation_id": id }),
    )
    .await;

    let messages = messages(&app, &user).await?;
    let roles = messages.iter().map(|message| &message["role"]).collect::<Vec<_>>();
    assert_eq!(roles, ["user", "assistant", "user", "assistant"]);

    assert_eq!(messages[0]["content"], "What is here?");
    assert_eq!(messages[0]["steps"], json!([]));
    assert!(messages[0]["durationMs"].is_null());

    let run = &messages[1];
    assert_eq!(run["content"], "There are no resources.");
    assert_eq!(run["status"], "completed");
    assert!(run["durationMs"].is_u64());

    let steps = run["steps"].as_array().cloned().unwrap_or_default();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0]["kind"], "reasoning");
    assert_eq!(steps[0]["text"], "I should list the resources.");

    assert_eq!(steps[1]["kind"], "tool");
    assert_eq!(steps[1]["name"], "list_resources");
    assert_eq!(steps[1]["arguments"], json!({}));
    assert_eq!(steps[1]["state"], "completed");
    assert_eq!(steps[1]["result"]["resources"], json!([]));
    assert!(steps[1]["error"].is_null());

    assert_eq!(steps[2]["state"], "failed");
    assert_eq!(steps[2]["arguments"]["resource"], "missing");
    assert!(steps[2]["result"].is_null());
    assert_eq!(steps[2]["error"], "resource `missing` does not exist");

    assert_eq!(messages[3]["content"], "Nothing else.");
    assert_eq!(messages[3]["steps"], json!([]));

    Ok(())
}

#[laravel::test]
async fn malformed_payloads_fall_back_to_the_stored_text(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().script(script());
    send(&app, &user, json!({ "message": "What is here?" })).await;

    for payload in ["not json", "{}", r#"{"content":[{"type":"from_the_future"},7]}"#] {
        db::table("agent_conversation_messages")
            .update(db::values! { payload: payload })
            .await?;

        let messages = messages(&app, &user).await?;
        assert_eq!(messages.len(), 2, "{payload}");
        assert_eq!(messages[0]["content"], "What is here?");
        assert_eq!(messages[1]["content"], "There are no resources.");
        assert_eq!(messages[1]["steps"], json!([]));
    }

    Ok(())
}

#[laravel::test]
async fn a_run_without_a_reply_is_shown_as_failed(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().reply("Hello");
    send(&app, &user, json!({ "message": "Hi" })).await;
    delete_messages("assistant").await?;

    let messages = messages(&app, &user).await?;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[1]["status"], "failed");
    assert_eq!(messages[1]["content"], "");
    assert!(messages[1]["durationMs"].is_null());

    Ok(())
}

#[laravel::test]
async fn continuing_a_stopped_run_answers_its_open_tool_calls_first(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let fake = AssistantAgent::fake()
        .script([Reply::call("list_resources", json!({})), Reply::text("Done.")])
        .reply("Continued.");
    send(&app, &user, json!({ "message": "What is here?" })).await;

    // Leave what a run stopped during its tool call leaves: the prompt and the call.
    delete_messages("tool").await?;
    db::table("agent_conversation_messages")
        .filter(col("content").eq("Done."))
        .delete()
        .await?;

    let stopped = messages(&app, &user).await?;
    assert_eq!(stopped[1]["status"], "failed");
    assert_eq!(stopped[1]["steps"][0]["state"], "failed");
    assert_eq!(stopped[1]["steps"][0]["error"], "This tool call did not finish.");

    let id = conversation_id().await?;
    send(&app, &user, json!({ "message": "Go on", "conversation_id": id })).await;

    let replayed = fake.recorded().pop().map(|prompt| prompt.messages).unwrap_or_default();
    let roles = serde_json::to_value(&replayed)?;
    let roles = roles
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["role"].as_str())
        .filter(|role| *role != "system")
        .collect::<Vec<_>>();
    assert_eq!(roles, ["user", "assistant", "tool", "user"]);

    Ok(())
}

#[laravel::test]
async fn the_stream_carries_everything_the_live_trail_needs(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().script(script());

    let response = send(&app, &user, json!({ "message": "What is here?" })).await;
    let events = response
        .text()
        .split("\n\n")
        .filter_map(|block| {
            let name = block.lines().find_map(|line| line.strip_prefix("event: "))?;
            let data = block.lines().find_map(|line| line.strip_prefix("data: "))?;
            Some((name.to_string(), serde_json::from_str::<Value>(data).ok()?))
        })
        .collect::<Vec<_>>();
    let named = |name: &str| {
        events
            .iter()
            .filter(|(event, _)| event == name)
            .map(|(_, data)| data.clone())
            .collect::<Vec<_>>()
    };

    assert_eq!(named("reasoning_delta")[0]["delta"], "I should list the resources.");

    let calls = named("tool_call");
    assert_eq!(calls[0]["name"], "list_resources");
    let results = named("tool_result");
    assert_eq!(results[0]["result"]["id"], calls[0]["id"]);
    assert_eq!(results[0]["result"]["output"]["kind"], "json");
    assert_eq!(results[0]["result"]["failed"], false);
    assert_eq!(results[1]["result"]["failed"], true);

    let end = named("stream_end");
    assert_eq!(end.len(), 1);
    assert_eq!(end[0]["type"], "finished");
    assert_eq!(end[0]["text"], "There are no resources.");
    assert_eq!(end[0]["conversation_id"], json!(conversation_id().await?));
    assert_eq!(events.last().map(|(name, _)| name.as_str()), Some("stream_end"));

    Ok(())
}
