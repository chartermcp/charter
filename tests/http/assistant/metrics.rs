use app::actions::assistant_metrics::{self, Filters, Summary};
use app::ai::failure::FailureKind;
use app::ai::metrics::{self, Recorder};
use app::ai::{AssistantAgent, Identity};
use app::models::{AssistantRun, AssistantRunStatus, AssistantToolCall, AssistantToolStatus, User};
use laravel::ai::{Agent, FinishReason, ProviderTarget, Reply, StepResponse, StepResult, Usage, middleware_fn};
use laravel::db;
use laravel::str::Uuid;
use laravel::stream::StreamExt;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::Value;

use super::{admin, app_with, key};

async fn ask(app: &Application, user: &User, body: Value) -> (String, Uuid) {
    let response = app.post("/console/assistant/messages").acting_as(user).json(body).await;
    response.assert_ok();
    let header = |name| response.header(name).expect("the run is named").to_string();

    (
        header("x-assistant-conversation"),
        header("x-assistant-run").parse().expect("the run id is a uuid"),
    )
}

async fn everything() -> laravel::Result<Summary> {
    assistant_metrics::summary(&Filters::default()).await
}

fn at(time: &str) -> Timestamp {
    time.parse().expect("a valid timestamp")
}

#[laravel::test]
async fn a_finished_run_records_its_calls_tokens_and_lengths(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let usage = Usage {
        input_tokens: 100,
        output_tokens: 40,
        cache_read_input_tokens: Some(30),
        cache_write_input_tokens: Some(5),
        reasoning_tokens: Some(10),
    };
    let fake = AssistantAgent::fake()
        .script([
            Reply::calls(vec![
                ("list_resources".into(), json!({})),
                ("list_records".into(), json!({ "resource": "missing" })),
            ])
            .with_usage(usage),
            Reply::text("Héllo").with_usage(Usage {
                input_tokens: 200,
                output_tokens: 20,
                ..Usage::default()
            }),
        ])
        .prevent_stray_prompts();

    let (conversation, id) = ask(&app, &user, json!({ "message": "What's here?" })).await;

    let run = AssistantRun::find_or_fail(id).await?;
    assert_eq!(run.conversation_id, Some(conversation));
    assert_eq!(run.user_id, Some(user.id));
    assert_eq!(run.provider, "openai");
    assert_eq!(run.model.as_deref(), Some(fake.recorded()[0].model.as_str()));
    assert_eq!(run.status, AssistantRunStatus::Completed);
    assert_eq!(run.stopped_by.as_deref(), Some("model"));
    assert_eq!(run.finish_reason.as_deref(), Some("stop"));
    assert_eq!((run.model_calls, run.tool_calls), (2, 2));
    assert_eq!((run.input_tokens, run.output_tokens), (300, 60));
    assert_eq!(run.cache_read_tokens, Some(30));
    assert_eq!(run.cache_write_tokens, Some(5));
    assert_eq!(run.reasoning_tokens, Some(10));
    assert_eq!((run.prompt_chars, run.output_chars), (12, 5));
    assert!(run.duration_ms >= run.time_to_first_token_ms && run.time_to_first_token_ms.is_some());

    let calls = AssistantToolCall::query()
        .order_by(AssistantToolCall::tool.asc())
        .get()
        .await?;
    let seen = calls
        .iter()
        .map(|call| (call.tool.as_str(), call.status))
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [
            ("list_records", AssistantToolStatus::Failed),
            ("list_resources", AssistantToolStatus::Completed),
        ]
    );
    assert!(calls.iter().all(|call| call.duration_ms.is_some()));

    Ok(())
}

#[laravel::test]
async fn stored_metrics_hold_no_content_or_key_details(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let chosen = key(
        Some(user.id),
        "private-key-name",
        "openai",
        "sk-hidden-secret",
        true,
        false,
    )
    .await?;
    let _fake = AssistantAgent::fake().script([
        Reply::call("list_records", json!({ "resource": "hidden_argument" })).with_reasoning("hidden thought"),
        Reply::text("hidden answer"),
    ]);

    ask(
        &app,
        &user,
        json!({ "message": "hidden question", "key_id": chosen.id }),
    )
    .await;

    let stored: String = db::query!(
        "select (select string_agg(r::text, ' ') from _assistant_runs r) || \
         (select string_agg(t::text, ' ') from _assistant_tool_calls t)"
    )
    .select_one_as()
    .await?
    .expect("metrics were stored");

    for secret in [
        "hidden",
        "private-key-name",
        chosen.id.to_string().as_str(),
        user.email.as_str(),
    ] {
        assert!(!stored.contains(secret), "{secret} leaked into {stored}");
    }

    Ok(())
}

#[laravel::test]
async fn running_out_of_steps_is_counted_and_the_last_call_is_skipped(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().script((0..8).map(|_| Reply::call("list_resources", json!({}))));

    ask(&app, &user, json!({ "message": "Keep looking" })).await;

    let metrics = everything().await?.metrics;
    assert_eq!(metrics.truncations.step_limit, 1);
    assert_eq!(metrics.totals.model_calls, 8);
    let tool = &metrics.tools[0];
    assert_eq!((tool.calls, tool.completed, tool.skipped), (8, 7, 1));

    Ok(())
}

#[laravel::test]
async fn an_invented_tool_name_is_stored_as_unknown(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake().script([Reply::call("my_secret_password", json!({}))]);

    let (_, id) = ask(&app, &user, json!({ "message": "Hi" })).await;

    assert_eq!(AssistantRun::find_or_fail(id).await?.status, AssistantRunStatus::Failed);
    let call = AssistantToolCall::query().first_or_fail().await?;
    assert_eq!(call.tool, "unknown");
    assert_eq!(call.status, AssistantToolStatus::Skipped);
    assert_eq!(call.duration_ms, None);

    Ok(())
}

#[laravel::test]
async fn a_reply_cut_off_at_the_output_limit_is_counted(_app: Application) -> laravel::Result<()> {
    let cut_off = middleware_fn(|_, _| async {
        let mut response = StepResponse::text("Once upon", "openai", "gpt-test");
        response.finish_reason = FinishReason::Length;
        Ok(StepResult::respond(response))
    });
    let prompt = AssistantAgent::new(&Identity::LocalCli, ProviderTarget::from("openai"))
        .await?
        .prompt("Tell me")
        .middleware(cut_off);

    let (recorder, mut stream) = Recorder::start(
        laravel::str::uuid7(),
        &Identity::LocalCli,
        None,
        "openai",
        "Tell me",
        prompt,
    )
    .await;
    while let Some(event) = stream.next().await {
        recorder.observe(&event);
    }
    recorder.finish().await;

    assert_eq!(everything().await?.metrics.truncations.output_limit, 1);

    Ok(())
}

#[laravel::test]
async fn a_stop_request_marks_a_disconnected_run_in_either_order(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let identity = Identity::from(&user);
    let _fake = AssistantAgent::fake().reply("Hello");
    let (conversation, answered) = ask(&app, &user, json!({ "message": "Hi" })).await;

    let begin = async |id| {
        let prompt = AssistantAgent::new(&identity, ProviderTarget::from("openai"))
            .await?
            .prompt("Again");
        Ok::<_, laravel::Error>(Recorder::start(id, &identity, Some(&conversation), "openai", "Again", prompt).await)
    };

    let early = laravel::str::uuid7();
    let (recorder, _stream) = begin(early).await?;
    metrics::request_stop(&conversation, early).await;
    recorder.finish().await;

    let late = laravel::str::uuid7();
    let (recorder, _stream) = begin(late).await?;
    recorder.finish().await;
    assert_eq!(
        AssistantRun::find_or_fail(late).await?.status,
        AssistantRunStatus::Disconnected
    );
    metrics::request_stop(&conversation, late).await;

    app.post(format!("/console/assistant/conversations/{conversation}/stopped-runs"))
        .acting_as(&user)
        .json(json!({ "run_id": answered }))
        .await
        .assert_status(204);

    for id in [early, late] {
        assert_eq!(
            AssistantRun::find_or_fail(id).await?.status,
            AssistantRunStatus::Stopped
        );
    }
    let answered = AssistantRun::find_or_fail(answered).await?;
    assert_eq!(answered.status, AssistantRunStatus::Completed);
    assert!(answered.stop_requested);

    Ok(())
}

#[laravel::test]
async fn conversation_metrics_cover_only_that_conversation_and_outlive_it(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake()
        .script([Reply::call("list_resources", json!({})), Reply::text("One")])
        .reply("Two")
        .reply("Elsewhere");

    let (conversation, first) = ask(&app, &user, json!({ "message": "First" })).await;
    let (_, second) = ask(
        &app,
        &user,
        json!({ "message": "Second", "conversation_id": conversation }),
    )
    .await;
    ask(&app, &user, json!({ "message": "Other" })).await;

    app.delete(format!("/console/assistant/conversations/{conversation}"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant");

    let found = assistant_metrics::for_conversation(&conversation)
        .await?
        .expect("metrics outlive the conversation");
    assert_eq!(found.user_id, Some(user.id));
    assert_eq!(found.runs.iter().map(|run| run.id).collect::<Vec<_>>(), [first, second]);
    assert_eq!(found.runs[0].tool_call_log.len(), 1);
    assert_eq!(found.metrics.totals.runs, 2);
    assert_eq!(found.metrics.totals.model_calls, 3);
    assert_eq!(found.metrics.totals.input_tokens, 30);
    assert_eq!(found.metrics.models.len(), 1);
    assert_eq!(found.metrics.models[0].provider, "openai");
    assert_eq!(found.metrics.tools[0].calls, 1);

    assert!(assistant_metrics::for_conversation("missing").await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_summary_combines_and_breaks_down_every_run(_app: Application) -> laravel::Result<()> {
    let empty = everything().await?;
    assert_eq!(empty, Summary::default());

    let (ada, grace) = (laravel::str::uuid7(), laravel::str::uuid7());
    let first = AssistantRun::factory()
        .state(move |run, _| {
            run.conversation_id(Some("a".to_string()))
                .user_id(Some(ada))
                .created_at(at("2026-12-01T10:00:00Z"))
        })
        .create()
        .await?;
    AssistantRun::factory()
        .state(move |run, _| {
            run.conversation_id(Some("a".to_string()))
                .user_id(Some(ada))
                .model_calls(3)
                .tool_calls(2)
                .duration_ms(Some(3000))
                .created_at(at("2026-12-01T11:00:00Z"))
        })
        .create()
        .await?;
    AssistantRun::factory()
        .state(move |run, _| {
            run.user_id(Some(grace))
                .provider("anthropic")
                .model(Some("claude-test".to_string()))
                .status(AssistantRunStatus::Failed)
                .failure_kind(Some(FailureKind::RateLimited))
                .duration_ms(Some(2000))
                .created_at(at("2026-12-02T10:00:00Z"))
        })
        .create()
        .await?;
    AssistantRun::factory()
        .state(|run, _| {
            run.conversation_id(None::<String>)
                .status(AssistantRunStatus::Stopped)
                .duration_ms(None::<i64>)
                .created_at(at("2026-12-02T12:00:00Z"))
        })
        .create()
        .await?;
    AssistantToolCall::factory()
        .for_(AssistantToolCall::run, &first)
        .create()
        .await?;

    let all = everything().await?;
    let metrics = &all.metrics;
    assert_eq!(metrics.totals.runs, 4);
    assert_eq!(metrics.totals.conversations, 3);
    assert_eq!(metrics.totals.active_users, 2);
    assert_eq!(metrics.totals.input_tokens, 400);
    assert_eq!(metrics.per_run.model_calls, 1.5);
    assert_eq!(metrics.per_conversation.model_calls, 2.0);
    assert_eq!(metrics.outcomes[&AssistantRunStatus::Completed], 2);
    assert_eq!(metrics.failures[&FailureKind::RateLimited], 1);
    assert_eq!(metrics.duration.avg_ms, Some(2000.0));
    assert!(metrics.duration.p95_ms.is_some_and(|p95| (p95 - 2900.0).abs() < 0.001));
    assert_eq!(metrics.time_to_first_token.avg_ms, Some(200.0));
    assert_eq!(metrics.models[0].provider, "openai");
    assert_eq!(metrics.models[0].totals.runs, 3);
    assert_eq!(metrics.tools[0].avg_ms, Some(10.0));
    assert_eq!(all.users[0].user_id, Some(ada));
    assert!(all.users.iter().any(|usage| usage.user_id.is_none()));
    assert_eq!(
        all.days.iter().map(|usage| usage.day.as_str()).collect::<Vec<_>>(),
        ["2026-12-01", "2026-12-02"]
    );

    let runs = async |filters: Filters| {
        Ok::<_, laravel::Error>(assistant_metrics::summary(&filters).await?.metrics.totals.runs)
    };
    assert_eq!(
        runs(Filters {
            since: Some(at("2026-12-01T10:30:00Z")),
            until: Some(at("2026-12-02T11:00:00Z")),
            ..Filters::default()
        })
        .await?,
        2
    );
    assert_eq!(
        runs(Filters {
            user_id: Some(ada),
            ..Filters::default()
        })
        .await?,
        2
    );
    let claude = assistant_metrics::summary(&Filters {
        provider: Some("anthropic".into()),
        model: Some("claude-test".into()),
        ..Filters::default()
    })
    .await?;
    assert_eq!(claude.metrics.totals.runs, 1);
    assert!(claude.metrics.tools.is_empty());

    assert_eq!(
        runs(Filters {
            terminal_only: true,
            ..Filters::default()
        })
        .await?,
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_windowed_summary_fills_empty_days_and_lists_conversations(_app: Application) -> laravel::Result<()> {
    let ada = laravel::str::uuid7();
    AssistantRun::factory()
        .state(move |run, _| {
            run.conversation_id(Some("listed".to_string()))
                .user_id(Some(ada))
                .created_at(at("2026-12-01T10:00:00Z"))
        })
        .create()
        .await?;
    let orphan = AssistantRun::factory()
        .state(|run, _| {
            run.conversation_id(None::<String>)
                .created_at(at("2026-12-03T10:00:00Z"))
        })
        .create()
        .await?;

    let filters = Filters {
        since: Some(at("2026-12-01T00:00:00Z")),
        until: Some(at("2026-12-03T23:59:59Z")),
        ..Filters::default()
    };
    let summary = assistant_metrics::summary(&filters).await?;
    assert_eq!(
        summary.days.iter().map(|usage| usage.day.as_str()).collect::<Vec<_>>(),
        ["2026-12-01", "2026-12-02", "2026-12-03"]
    );
    assert_eq!(summary.days[1].totals.runs, 0);

    let (rows, total) = assistant_metrics::conversations(&filters).await?;
    assert_eq!(total, 2);
    assert_eq!(rows[0].id, orphan.id.to_string());
    assert_eq!(rows[1].id, "listed");

    let found = assistant_metrics::for_conversation(&orphan.id.to_string())
        .await?
        .expect("a run without a conversation is its own conversation");
    assert_eq!(found.metrics.totals.runs, 1);

    let options = assistant_metrics::filter_options(&filters).await?;
    assert_eq!(options.providers, ["openai"]);
    assert!(options.has_terminal);
    assert_eq!(options.user_ids, [ada]);

    Ok(())
}

#[laravel::test]
async fn guests_and_members_cannot_open_assistant_metrics(app: Application) -> laravel::Result<()> {
    let member = User::factory().create().await?;

    app.get("/console/assistant/metrics").await.assert_redirect();
    app.get("/console/assistant/metrics")
        .acting_as(&member)
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn admins_see_the_default_seven_day_metrics_page(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    AssistantRun::factory()
        .state(move |run, _| run.user_id(Some(user.id)))
        .create()
        .await?;

    app.get("/console/assistant/metrics")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("console/assistant/Metrics")
        .equals("window", "7d")
        .equals("filters.provider", "")
        .equals("filters.model", "")
        .equals("filters.user", "")
        .equals("summary.totals.runs", 1)
        .equals("conversationTotal", 1)
        .equals("todayRuns", 1)
        .equals("chatUrl", "/console/assistant")
        .equals("metricsUrl", "/console/assistant/metrics")
        .has_count("summary.days", 7)
        .has("people")
        .has("conversations")
        .equals("selectedConversation", serde_json::Value::Null)
        .equals("assistantEnabled", true);

    Ok(())
}

#[laravel::test]
async fn metrics_filters_change_the_totals(app: Application) -> laravel::Result<()> {
    let ada = admin().await?;
    let grace = admin().await?;
    AssistantRun::factory()
        .state(move |run, _| {
            run.user_id(Some(ada.id))
                .provider("openai")
                .model(Some("gpt-test".to_string()))
        })
        .create()
        .await?;
    AssistantRun::factory()
        .state(move |run, _| {
            run.user_id(Some(grace.id))
                .provider("anthropic")
                .model(Some("claude-test".to_string()))
        })
        .create()
        .await?;
    AssistantRun::factory()
        .state(|run, _| run.user_id(None::<Uuid>).provider("openai"))
        .create()
        .await?;
    AssistantRun::factory()
        .state(move |run, _| {
            run.user_id(Some(ada.id))
                .created_at(laravel::now().minus(10.days()).timestamp())
        })
        .create()
        .await?;

    async fn totals(app: &Application, user: &User, query: &str) -> laravel::Result<i64> {
        Ok(app
            .get(format!("/console/assistant/metrics{query}"))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia()
            .page()
            .props["summary"]["totals"]["runs"]
            .as_i64()
            .unwrap_or_default())
    }

    assert_eq!(totals(&app, &ada, "").await?, 3);
    assert_eq!(totals(&app, &ada, "?window=30d").await?, 4);
    assert_eq!(totals(&app, &ada, "?provider=anthropic").await?, 1);
    assert_eq!(totals(&app, &ada, "?model=claude-test").await?, 1);
    assert_eq!(totals(&app, &ada, &format!("?user={}", ada.id)).await?, 1);
    assert_eq!(totals(&app, &ada, "?user=terminal").await?, 1);

    let terminal = app
        .get("/console/assistant/metrics?user=terminal")
        .acting_as(&ada)
        .await
        .assert_inertia();
    assert_eq!(terminal.page().props["filters"]["user"], json!("terminal"));
    assert_eq!(terminal.page().props["people"][0]["name"], json!("Terminal"));

    Ok(())
}

#[laravel::test]
async fn the_conversation_drawer_outlives_a_deleted_chat(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    let _fake = AssistantAgent::fake()
        .script([Reply::call("list_resources", json!({})), Reply::text("Hidden answer")])
        .reply("Other");

    let (conversation, _) = ask(&app, &user, json!({ "message": "Hidden question" })).await;
    ask(&app, &user, json!({ "message": "Elsewhere" })).await;

    app.delete(format!("/console/assistant/conversations/{conversation}"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/console/assistant");

    let page = app
        .get(format!("/console/assistant/metrics?conversation={conversation}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    let props = &page.page().props;
    assert_eq!(props["selectedConversation"]["id"], json!(conversation));
    assert_eq!(props["selectedConversation"]["userName"], json!(user.name));
    assert_eq!(props["selectedConversation"]["totals"]["runs"], json!(1));
    assert_eq!(props["selectedConversation"]["runs"][0]["status"], json!("completed"));
    assert_eq!(
        props["selectedConversation"]["toolMix"][0]["tool"],
        json!("list_resources")
    );
    assert!(props["selectedConversation"].get("title").is_none());
    assert!(props["selectedConversation"]["runs"][0].get("prompt").is_none());

    let encoded = serde_json::to_string(props)?;
    for secret in ["Hidden question", "Hidden answer", "list_resources\":{"] {
        assert!(!encoded.contains(secret), "{secret} leaked into metrics props");
    }

    app.get("/console/assistant/metrics?conversation=missing")
        .acting_as(&user)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test]
async fn metrics_stay_readable_when_assistant_is_off(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    AssistantRun::factory().create().await?;
    app::models::AiSetting::set_enabled(false).await?;

    app.get("/console/assistant/metrics")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("console/assistant/Metrics")
        .equals("assistantEnabled", false)
        .equals("summary.totals.runs", 1);

    Ok(())
}

fn disabled_app() -> Application {
    app_with(&[("CHARTER_DISABLE_AI", "true")])
}

#[laravel::test(app = disabled_app)]
async fn metrics_stay_readable_when_assistant_is_disabled_by_env(app: Application) -> laravel::Result<()> {
    let user = admin().await?;
    AssistantRun::factory().create().await?;

    app.get("/console/assistant/metrics")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("console/assistant/Metrics")
        .equals("assistantEnabled", false)
        .equals("summary.totals.runs", 1);

    Ok(())
}
