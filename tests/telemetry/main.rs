use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use app::config::opentelemetry::from_env;
use app::models::{Role, User};
use app::support::ledger;
use laravel::config::Env;
use laravel::testing::prelude::*;
use tracing::Event;
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber;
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
