use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use app::ai::metrics::Recorder;
use app::ai::{AssistantAgent, Identity};
use app::config::opentelemetry::from_env;
use app::models::{Role, User};
use app::support::ledger;
use laravel::ai::{Agent, ProviderTarget, Reply};
use laravel::config::Env;
use laravel::stream::StreamExt;
use laravel::testing::prelude::*;
use tracing::Event;
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber;
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, Registry};

fn config(vars: &[(&str, &str)]) -> laravel::config::opentelemetry::OpenTelemetry {
    from_env(&Env::from_iter(vars.iter().copied()))
}

#[test]
fn export_is_off_without_an_endpoint() {
    assert_eq!(config(&[]).endpoint, None);
    assert_eq!(config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "")]).endpoint, None);
    assert_eq!(config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "   ")]).endpoint, None);
}

#[test]
fn a_base_endpoint_exports_traces_to_the_collector() {
    let otel = config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "http://localhost:4318/")]);

    assert_eq!(otel.endpoint.as_deref(), Some("http://localhost:4318/v1/traces"));
}

#[test]
fn an_endpoint_that_is_not_an_http_url_turns_export_off() {
    assert_eq!(
        config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "localhost:4317")]).endpoint,
        None
    );
    assert_eq!(
        config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "grpc://collector")]).endpoint,
        None
    );
    assert_eq!(
        config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", " http://localhost:4318")]).endpoint,
        None
    );
}

#[test]
fn the_service_name_is_always_charter() {
    let otel = config(&[
        ("OTEL_SERVICE_NAME", "other"),
        (
            "OTEL_RESOURCE_ATTRIBUTES",
            "service.name=other,deployment.environment.name=local",
        ),
    ]);

    assert_eq!(otel.service_name.as_deref(), Some("charter"));
    assert!(!otel.resource_attributes.contains_key("service.name"));
    assert_eq!(
        otel.resource_attributes
            .get("deployment.environment.name")
            .map(String::as_str),
        Some("local")
    );
}

/// Collects each event's message and fields as `name=value` text.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> Layer<S> for Captured {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        struct Fields(String);

        impl Visit for Fields {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                let _ = write!(self.0, " {}={value:?}", field.name());
            }
        }

        let mut fields = Fields(event.metadata().target().to_owned());
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}

#[laravel::test]
async fn a_ledger_entry_logs_its_ids_but_not_personal_data(_app: Application) -> laravel::Result<()> {
    let captured = Captured::default();
    let subscriber = Registry::default().with(captured.clone());

    async {
        let admin = Role::factory().state(|role, _| role.name("admin")).create().await?;
        let actor = User::factory()
            .state(|user, _| user.email("root@example.com"))
            .create()
            .await?;
        actor.assign_role(&admin).await?;
        ledger::acting_as(&actor).await?;

        Role::factory().state(|role, _| role.name("editor")).create().await?;

        Ok::<_, laravel::Error>(())
    }
    .with_subscriber(subscriber)
    .await?;

    let lines = captured.0.lock().unwrap().clone();
    let line = lines
        .iter()
        .find(|line| line.contains("ledger.action=role.created") && line.contains("actor.id="))
        .unwrap_or_else(|| panic!("no ledger event with an actor in {lines:#?}"));

    assert!(line.contains("ledger.entry_id="));
    assert!(line.contains("ledger.source=\"cli\""));
    assert!(line.contains("object.type=\"role\""));

    let everything = lines.join("\n");
    assert!(!everything.contains("root@example.com"));
    assert!(!everything.contains("editor"));

    Ok(())
}

#[derive(Clone, Debug, Default)]
struct CapturedSpan {
    name: String,
    parent: Option<String>,
    fields: BTreeMap<String, String>,
}

impl Visit for CapturedSpan {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.fields.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Default)]
struct Spans(Arc<Mutex<BTreeMap<u64, CapturedSpan>>>);

impl Spans {
    fn named(&self, name: &str) -> CapturedSpan {
        let spans = self.0.lock().unwrap();
        spans
            .values()
            .find(|span| span.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name} span in {spans:#?}"))
    }
}

impl<S> Layer<S> for Spans
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let mut span = CapturedSpan {
            name: attributes.metadata().name().to_owned(),
            parent: context
                .span(id)
                .and_then(|span| span.parent())
                .map(|parent| parent.name().to_owned()),
            ..CapturedSpan::default()
        };
        attributes.record(&mut span);
        self.0.lock().unwrap().insert(id.into_u64(), span);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _: Context<'_, S>) {
        if let Some(span) = self.0.lock().unwrap().get_mut(&id.into_u64()) {
            values.record(span);
        }
    }
}

async fn traced_run(owner: &Identity, conversation: &str) -> laravel::Result<Spans> {
    let spans = Spans::default();
    let subscriber = Registry::default().with(spans.clone());

    Box::pin(async {
        let prompt = AssistantAgent::new(owner, ProviderTarget::from("openai"))
            .await?
            .for_user(owner)
            .resume(conversation)
            .prompt("hidden question");
        let (recorder, mut stream) = Recorder::start(
            laravel::str::uuid7(),
            owner,
            Some(conversation),
            "openai",
            "hidden question",
            prompt,
        )
        .await;
        while let Some(event) = stream.next().await {
            recorder.observe(&event);
        }
        recorder.finish().await;

        Ok::<_, laravel::Error>(())
    })
    .with_subscriber(subscriber)
    .await?;

    Ok(spans)
}

#[laravel::test]
async fn an_assistant_run_records_metrics_on_spans_but_no_content(_app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("root@example.com"))
        .create()
        .await?;
    let owner = Identity::from(&user);
    let _fake = AssistantAgent::fake().script([
        Reply::call("list_records", json!({ "resource": "hidden_argument" })),
        Reply::text("hidden answer"),
    ]);
    let conversation = app::ai::conversations::start(&owner, "hidden question", &json!({})).await?;

    let spans = traced_run(&owner, &conversation).await?;

    let run = spans.named("assistant.run");
    let field = |name: &str| run.fields.get(name).map(String::as_str);
    assert_eq!(field("user.id"), Some(user.id.to_string().as_str()));
    assert_eq!(field("gen_ai.conversation.id"), Some(conversation.as_str()));
    assert_eq!(field("gen_ai.provider.name"), Some("openai"));
    assert!(field("gen_ai.request.model").is_some());
    assert_eq!(field("gen_ai.usage.input_tokens"), Some("20"));
    assert_eq!(field("gen_ai.usage.output_tokens"), Some("20"));
    assert_eq!(field("assistant.status"), Some("completed"));
    assert_eq!(field("assistant.model_calls"), Some("2"));
    assert_eq!(field("assistant.tool_calls"), Some("1"));
    assert_eq!(field("assistant.prompt_chars"), Some("15"));
    assert_eq!(field("assistant.output_chars"), Some("13"));
    assert!(field("assistant.duration_ms").is_some());
    assert!(field("assistant.time_to_first_token_ms").is_some());
    assert_eq!(field("otel.status_code"), None);

    let tool = spans.named("assistant.tool");
    assert_eq!(tool.parent.as_deref(), Some("assistant.run"));
    assert_eq!(tool.fields["gen_ai.tool.name"], "list_records");
    assert_eq!(tool.fields["assistant.tool.status"], "failed");
    assert!(tool.fields.contains_key("assistant.duration_ms"));

    let recorded = format!("{run:?} {tool:?}");
    assert!(!recorded.contains("hidden") && !recorded.contains("root@example.com"));

    Ok(())
}

#[laravel::test]
async fn a_failed_assistant_run_fails_its_span(_app: Application) -> laravel::Result<()> {
    let _fake = AssistantAgent::fake().script([Reply::call("hidden_tool", json!({}))]);
    let conversation = app::ai::conversations::start(&Identity::LocalCli, "Hi", &json!({})).await?;

    let spans = traced_run(&Identity::LocalCli, &conversation).await?;

    let run = spans.named("assistant.run");
    assert_eq!(run.fields["assistant.status"], "failed");
    assert_eq!(run.fields["error.type"], "other");
    assert_eq!(run.fields["otel.status_code"], "error");
    assert!(!format!("{run:?}").contains("hidden"));

    Ok(())
}
