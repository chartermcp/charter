use std::net::TcpListener;
use std::sync::OnceLock;

use app::ai::providers::{self, Credential};
use app::ai::{AssistantAgent, Identity};
use app::models::{AiProviderKey, AiSetting, AssistantRun, AssistantRunStatus, User};
use laravel::ai::{Agent, Reply};
use laravel::console::Signal;
use laravel::db::{self, col};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::Value;

const CREDENTIAL: &str = "Which credential should Assistant use?";
const START: &str = "How would you like to start?";
const ASK: &str = "Ask Charter";

fn app_with(envs: &[(&'static str, &'static str)]) -> Application {
    app::testing::configure().with_envs(envs.iter().copied()).create()
}

fn environment(provider: &str) -> Credential {
    Credential {
        key_id: None,
        key_name: None,
        provider: provider.into(),
    }
}

fn stored(key: &AiProviderKey) -> Credential {
    Credential {
        key_id: Some(key.id),
        key_name: Some(key.name.clone()),
        provider: key.provider.clone(),
    }
}

async fn key(owner: Option<Uuid>, name: &str, provider: &str, secret: &str) -> laravel::Result<AiProviderKey> {
    create!(AiProviderKey {
        user_id: owner,
        name: name.to_string(),
        provider: provider.to_string(),
        encrypted_key: Some(secret.to_string()),
        key_prefix: Some("sk-t".to_string()),
        enabled: true,
        is_default: true,
        created_by: owner,
    })
    .await
}

async fn offered() -> laravel::Result<Vec<Credential>> {
    providers::credentials(&Identity::LocalCli).await
}

async fn conversations() -> laravel::Result<Vec<(String, String, Value)>> {
    let rows: Vec<(String, String, Option<String>)> = db::table("agent_conversations")
        .select(["id", "participant_type", "meta"])
        .order_by(col("created_at").asc())
        .get()
        .await?;

    rows.into_iter()
        .map(|(id, participant, meta)| {
            Ok((
                id,
                participant,
                serde_json::from_str(meta.as_deref().unwrap_or("null"))?,
            ))
        })
        .collect()
}

#[laravel::test]
async fn a_question_prints_its_trail_and_answer(app: Application) -> laravel::Result<()> {
    let fake = AssistantAgent::fake().script([
        Reply::call("list_resources", json!({})).with_reasoning("Look at the resources first."),
        Reply::call("list_records", json!({ "resource": "missing" })),
        Reply::text("Two posts.\n\n| Title | Views |\n| --- | --- |\n| Launch | 7 |\n\n```json\n{ \"views\": 7 }\n```"),
    ]);

    let result = app
        .command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "Which posts are popular?")
        .expects_question(ASK, "/steps")
        .expects_question(ASK, "/exit")
        .await;

    result
        .assert_successful()
        .assert_error_output_contains("Thought: Look at the resources first.")
        .assert_error_output_contains("list_resources · 0 resources")
        .assert_error_output_contains("list_records missing · failed: resource `missing` does not exist")
        .assert_error_output_contains("Worked for")
        .assert_output_contains("Two posts.")
        .assert_output_contains("│ Launch")
        .assert_output_missing("| Launch")
        .assert_output_contains("{ \"views\": 7 }")
        .assert_output_contains("\"resource\": \"missing\"");
    fake.assert_prompted_times(1);
    fake.assert_tool_called("list_resources");

    Ok(())
}

#[laravel::test]
async fn follow_ups_and_resumed_sessions_continue_one_conversation(app: Application) -> laravel::Result<()> {
    let fake = AssistantAgent::fake()
        .reply("First answer")
        .reply("Second answer")
        .reply("Third answer");

    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "First question")
        .expects_question(ASK, "Second question")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();

    let stored = conversations().await?;
    assert_eq!(stored.len(), 1);
    let id = stored[0].0.clone();

    app.command("assistant")
        .expects_choice(START, true)
        .expects_search("Which conversation?", "first", id.clone())
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "Third question")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful()
        .assert_output_contains("> First question")
        .assert_output_contains("Second answer")
        .assert_output_contains("Third answer");

    assert_eq!(conversations().await?.len(), 1);
    let replayed = serde_json::to_string(&fake.recorded()[2].messages)?;
    assert!(replayed.contains("First answer") && replayed.contains("Second question"));

    app.command(&format!("assistant --conversation {id}"))
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "/new")
        .expects_question(ASK, "Fresh question")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();
    assert_eq!(conversations().await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn terminal_and_web_conversations_never_mix(app: Application) -> laravel::Result<()> {
    let role = app::models::Role::factory()
        .state(|role, _| role.name("admin"))
        .create()
        .await?;
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    let _fake = AssistantAgent::fake().reply("Hello");

    app.post("/console/assistant/messages")
        .acting_as(&user)
        .json(json!({ "message": "From the web" }))
        .await
        .assert_ok();
    let web = conversations().await?[0].0.clone();

    app.command(&format!("assistant --conversation {web}"))
        .await
        .assert_exit_code(3)
        .assert_error_output_contains("error[lookup.not_found]:");

    // No start menu: the web conversation is not offered.
    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "From the terminal")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();

    let stored = conversations().await?;
    let terminal = stored
        .iter()
        .find(|(id, ..)| *id != web)
        .ok_or_else(|| laravel::Error::msg("the terminal conversation was not stored"))?;
    assert_eq!(terminal.1, "charter_cli");

    app.get(format!("/console/assistant?conversation={}", terminal.0))
        .acting_as(&user)
        .await
        .assert_status(404);
    let page = app
        .get("/console/assistant")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(page.page().props["conversations"].as_array().map(Vec::len), Some(1));

    Ok(())
}

#[laravel::test]
async fn system_keys_and_the_environment_can_be_chosen_but_personal_keys_cannot(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let personal = key(Some(user.id), "Personal", "openai", "sk-personal-secret").await?;
    let system = key(None, "Shared", "openai", "sk-system-secret").await?;
    let _fake = AssistantAgent::fake().reply("Hello");

    let result = app
        .command("assistant")
        .expects_choice(CREDENTIAL, stored(&system))
        .expects_question(ASK, "With the shared key")
        .expects_question(ASK, "/new")
        .expects_question(ASK, "/key")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "With the environment")
        .expects_question(ASK, "/exit")
        .await;
    result.assert_successful();
    for secret in ["sk-personal-secret", "sk-system-secret", "env-openai-key"] {
        result.assert_output_missing(secret).assert_error_output_missing(secret);
    }

    let stored_conversations = conversations().await?;
    assert_eq!(stored_conversations[0].2["key_id"], json!(system.id));
    assert_eq!(stored_conversations[1].2["key_source"], "environment");

    let offered = offered().await?;
    assert!(offered.contains(&stored(&system)));
    assert!(!offered.contains(&stored(&personal)));

    Ok(())
}

fn override_app() -> Application {
    app_with(&[("CHARTER_AI_KEY_OVERRIDE", "true")])
}

#[laravel::test(app = override_app)]
async fn key_override_offers_only_the_environment(app: Application) -> laravel::Result<()> {
    let system = key(None, "Shared", "openai", "sk-system-secret").await?;
    let _fake = AssistantAgent::fake().reply("Hello");

    let offered = offered().await?;
    assert!(!offered.contains(&stored(&system)));
    assert!(offered.iter().all(|credential| credential.key_id.is_none()));

    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "Hi")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();
    assert_eq!(conversations().await?[0].2["key_source"], "environment");

    Ok(())
}

fn disabled_provider_app() -> Application {
    app_with(&[
        ("CHARTER_AI_DISABLED_PROVIDERS", "openai"),
        ("ANTHROPIC_API_KEY", "env-anthropic-key"),
    ])
}

#[laravel::test(app = disabled_provider_app)]
async fn disabled_providers_are_not_offered(app: Application) -> laravel::Result<()> {
    let system = key(None, "Shared", "openai", "sk-system-secret").await?;
    let _fake = AssistantAgent::fake().reply("Hello");

    let offered = offered().await?;
    assert!(!offered.contains(&stored(&system)));
    assert!(!offered.contains(&environment("openai")));

    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("anthropic"))
        .expects_question(ASK, "Hi")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();

    Ok(())
}

fn disabled_app() -> Application {
    app_with(&[("CHARTER_DISABLE_AI", "true")])
}

#[laravel::test(app = disabled_app)]
async fn the_environment_can_disable_the_command(app: Application) -> laravel::Result<()> {
    let result = app.command("assistant").await;

    result
        .assert_exit_code(5)
        .assert_error_output_contains("error[assistant.unavailable]: Assistant is disabled by CHARTER_DISABLE_AI.");
    assert!(result.output().is_empty(), "failures must not write stdout");

    Ok(())
}

#[laravel::test]
async fn turning_assistant_off_disables_the_command(app: Application) -> laravel::Result<()> {
    AiSetting::set_enabled(false).await?;

    app.command("assistant")
        .await
        .assert_exit_code(5)
        .assert_error_output_contains("An operator turned Assistant off.");

    Ok(())
}

fn console_disabled_app() -> Application {
    app_with(&[("CHARTER_DISABLE_CONSOLE", "true")])
}

#[laravel::test(app = console_disabled_app)]
async fn hiding_the_web_console_keeps_the_command(app: Application) -> laravel::Result<()> {
    let _fake = AssistantAgent::fake().reply("Still here");

    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "Hi")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful()
        .assert_output_contains("Still here");

    Ok(())
}

#[laravel::test]
async fn without_a_terminal_it_fails_before_prompting_a_provider(app: Application) -> laravel::Result<()> {
    let fake = AssistantAgent::fake().reply("Hello");

    for command in ["assistant", "assistant --no-interaction"] {
        let result = app.command(command).await;
        result
            .assert_exit_code(7)
            .assert_error_output_contains("error[prompt.input_ended]:")
            .assert_error_output_contains("needs an interactive terminal");
        assert!(result.output().is_empty(), "failures must not write stdout");
    }

    let result = app.command("assistant --json").await;
    result.assert_exit_code(7);
    assert!(result.output().is_empty(), "failures must not write stdout");
    let error: Value = serde_json::from_str(result.error_output().trim())?;
    assert_eq!(error["error"]["code"], "prompt.input_ended");

    fake.assert_not_prompted();

    Ok(())
}

#[laravel::test]
async fn an_interrupt_stops_the_run_and_keeps_the_session(app: Application) -> laravel::Result<()> {
    let _fake = AssistantAgent::fake().reply("Never shown").reply("After the stop");

    let result = app
        .command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "Stop this")
        .expects_question(ASK, "Try again")
        .expects_question(ASK, "/exit")
        .sends_signal(Signal::Interrupt)
        .await;

    result
        .assert_successful()
        .assert_error_output_contains("Stopped.")
        .assert_error_output_contains("Worked for");
    assert_eq!(conversations().await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn terminal_runs_record_metrics_without_a_user(app: Application) -> laravel::Result<()> {
    let _fake = AssistantAgent::fake().script([Reply::call("list_resources", json!({})), Reply::text("Done")]);

    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "What is here?")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();

    let run = AssistantRun::query().first_or_fail().await?;
    assert_eq!(run.conversation_id, Some(conversations().await?.remove(0).0));
    assert_eq!(run.user_id, None);
    assert_eq!(run.status, AssistantRunStatus::Completed);
    assert_eq!((run.model_calls, run.tool_calls), (2, 1));

    Ok(())
}

/// A provider that accepts connections and never answers, so an interrupt always lands mid-run.
fn silent_provider_app() -> Application {
    static LISTENER: OnceLock<TcpListener> = OnceLock::new();
    let listener = LISTENER.get_or_init(|| TcpListener::bind("127.0.0.1:0").expect("a free port"));
    let url = format!("http://{}/v1", listener.local_addr().expect("a bound address"));

    app::testing::configure()
        .with_envs([
            ("OPENAI_API_KEY", String::new()),
            ("AI_PROVIDER", "ollama".to_string()),
            ("OLLAMA_URL", url),
        ])
        .create()
}

#[laravel::test(app = silent_provider_app)]
async fn an_interrupted_run_is_recorded_as_stopped(app: Application) -> laravel::Result<()> {
    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("ollama"))
        .expects_question(ASK, "Stop this")
        .expects_question(ASK, "/exit")
        .sends_signal(Signal::Interrupt)
        .await
        .assert_successful();

    let run = AssistantRun::query().first_or_fail().await?;
    assert_eq!(run.status, AssistantRunStatus::Stopped);
    assert_eq!(run.prompt_chars, 9);
    assert!(run.duration_ms.is_some());

    Ok(())
}

#[laravel::test]
async fn a_stopped_run_reopens_as_stopped(app: Application) -> laravel::Result<()> {
    let _fake = AssistantAgent::fake().reply("Cut off");
    app.command("assistant")
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "Stop this")
        .expects_question(ASK, "/exit")
        .await
        .assert_successful();

    let (id, _, meta) = conversations().await?.remove(0);
    let run_id = serde_json::from_value(meta["run_id"].clone())?;
    db::table("agent_conversation_messages")
        .filter(col("role").eq("assistant"))
        .delete()
        .await?;
    assert!(app::ai::conversations::stop_run(&Identity::LocalCli, &id, run_id).await?);

    app.command(&format!("assistant --conversation {id}"))
        .expects_choice(CREDENTIAL, environment("openai"))
        .expects_question(ASK, "/exit")
        .await
        .assert_successful()
        .assert_error_output_contains("You stopped this run.")
        .assert_error_output_missing("This run did not finish.");

    Ok(())
}

fn no_credential_app() -> Application {
    app_with(&[("OPENAI_API_KEY", "")])
}

#[laravel::test(app = no_credential_app)]
async fn without_a_credential_it_asks_for_a_system_key(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    key(Some(user.id), "Personal", "openai", "sk-personal-secret").await?;

    app.command("assistant")
        .await
        .assert_exit_code(5)
        .assert_error_output_contains("No usable AI credential is available.")
        .assert_error_output_contains("Add a system key");

    Ok(())
}

fn override_without_environment_app() -> Application {
    app_with(&[("CHARTER_AI_KEY_OVERRIDE", "true"), ("OPENAI_API_KEY", "")])
}

#[laravel::test(app = override_without_environment_app)]
async fn key_override_without_an_environment_credential_does_not_suggest_a_system_key(
    app: Application,
) -> laravel::Result<()> {
    key(None, "Shared", "openai", "sk-system-secret").await?;

    app.command("assistant")
        .await
        .assert_exit_code(5)
        .assert_error_output_contains("CHARTER_AI_KEY_OVERRIDE is enabled")
        .assert_error_output_missing("Add a system key");

    Ok(())
}
