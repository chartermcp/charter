use app::ai::AssistantAgent;
use app::models::User;
use laravel::ai::{Agent, Reply};
use laravel::db::{self, col};
use laravel::testing::prelude::*;
use serde_json::Value;

use super::admin;

struct Run {
    conversation: String,
    id: String,
}

async fn send(app: &Application, user: &User, body: Value) -> Run {
    let response = app.post("/console/assistant/messages").acting_as(user).json(body).await;
    response.assert_ok();
    let header = |name| response.header(name).expect("the run is named").to_string();

    Run {
        conversation: header("x-assistant-conversation"),
        id: header("x-assistant-run"),
    }
}

fn stops(run: &Run) -> String {
    format!("/console/assistant/conversations/{}/stopped-runs", run.conversation)
}

async fn messages(app: &Application, user: &User, run: &Run) -> Vec<Value> {
    let page = app
        .get(format!("/console/assistant?conversation={}", run.conversation))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();

    page.page().props["conversation"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Leave what a run cut off during its second tool call leaves behind.
async fn cut_off(run: &Run) -> laravel::Result<()> {
    let rows: Vec<i64> = db::table("agent_conversation_messages")
        .select(["id"])
        .filter(col("conversation_id").eq(run.conversation.as_str()))
        .order_by(col("id").asc())
        .pluck(col("id"))
        .await?;

    db::table("agent_conversation_messages")
        .filter(col("id").is_in(rows[4..].to_vec()))
        .delete()
        .await?;

    Ok(())
}

fn script() -> [Reply; 3] {
    [
        Reply::call("list_resources", json!({})),
        Reply::call("list_records", json!({ "resource": "missing" })),
        Reply::text("There are no resources."),
    ]
}

#[laravel::test]
async fn a_stopped_first_message_reopens_as_stopped_and_can_be_continued(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().script(script()).reply("Continued.");
    let run = send(&app, &user, json!({ "message": "What is here?" })).await;
    cut_off(&run).await?;

    let reopened = messages(&app, &user, &run).await;
    assert_eq!(reopened[1]["status"], "failed", "a lost connection is not a stop");

    app.post(stops(&run))
        .acting_as(&user)
        .json(json!({ "run_id": run.id }))
        .await
        .assert_status(204);

    let assert_stopped = |message: &Value| {
        assert_eq!(message["status"], "stopped");
        assert_eq!(message["content"], "");
        assert_eq!(message["steps"][0]["state"], "completed");
        assert_eq!(message["steps"][0]["result"]["resources"], json!([]));
        assert_eq!(message["steps"][1]["state"], "stopped");
        assert!(message["steps"][1]["error"].is_null());
    };
    let reopened = messages(&app, &user, &run).await;
    assert_eq!(reopened.len(), 2);
    assert_stopped(&reopened[1]);

    let next = send(
        &app,
        &user,
        json!({ "message": "Go on", "conversation_id": run.conversation }),
    )
    .await;
    assert_eq!(next.conversation, run.conversation);
    assert_ne!(next.id, run.id);
    app.assert_database_count("agent_conversations", 1).await;

    let continued = messages(&app, &user, &run).await;
    assert_eq!(continued.len(), 4);
    assert_stopped(&continued[1]);
    assert_eq!(continued[3]["status"], "completed");
    assert_eq!(continued[3]["content"], "Continued.");

    Ok(())
}

#[laravel::test]
async fn a_run_that_answered_before_the_stop_stays_completed(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().reply("Hello");
    let run = send(&app, &user, json!({ "message": "Hi" })).await;

    app.post(stops(&run))
        .acting_as(&user)
        .json(json!({ "run_id": run.id }))
        .await
        .assert_status(204);

    let messages = messages(&app, &user, &run).await;
    assert_eq!(messages[1]["status"], "completed");
    assert_eq!(messages[1]["content"], "Hello");

    Ok(())
}

#[laravel::test]
async fn only_the_owner_can_mark_a_run_as_stopped(app: Application) -> laravel::Result<()> {
    let owner = admin().await?;
    let other = admin().await?;
    let _fake = AssistantAgent::fake().script(script()).reply("Hello");
    let run = send(&app, &owner, json!({ "message": "What is here?" })).await;
    let theirs = send(&app, &other, json!({ "message": "Hi" })).await;
    cut_off(&run).await?;

    app.post(stops(&run))
        .json(json!({ "run_id": run.id }))
        .await
        .assert_status(401);
    app.post(stops(&run))
        .acting_as(&other)
        .json(json!({ "run_id": run.id }))
        .await
        .assert_status(404);
    app.post(stops(&theirs))
        .acting_as(&other)
        .json(json!({ "run_id": run.id }))
        .await
        .assert_status(404);

    assert_eq!(messages(&app, &owner, &run).await[1]["status"], "failed");

    Ok(())
}
