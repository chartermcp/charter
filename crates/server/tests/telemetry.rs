//! Integration coverage for the `otel` wiring added in this chunk: the HTTP
//! request metric emitted by `otel::instrument`, the resource-handler span
//! attributes set in `handlers::records`, the `charter.record.found` /
//! `charter.error.code` error tagging in `map_error`, and the trace-context
//! stamped onto a dispatched `WebhookDeliveryJob`.
//!
//! Uses `otel::testing::Recorder` instead of a live OTLP collector — see
//! `crates/otel/src/testing.rs` for exactly what it records. Boots the real
//! `server` router (wrapped with the same `otel::instrument` layer
//! `Server::run` applies, outermost, after every merge) against a throwaway
//! Postgres testcontainer and drives it over HTTP with `reqwest`, mirroring
//! the harness in `tests/records.rs` / `tests/records_dataplane.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

mod common;

use std::sync::Arc;

use db::{Database, Webhooks};
use otel::testing::Recorder;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::Row;
use tokio::net::TcpListener;
use uuid::Uuid;

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};

/// Boot `state`'s router wrapped with `otel::instrument` (the same outermost
/// layer `Server::run` applies after every merge) on an ephemeral port, and
/// return its base URL. Plain `server::router(state)` alone — what
/// `tests/records.rs` spawns — never runs the otel HTTP middleware, since
/// that layer is applied by `Server::run`, not by `router()` itself.
async fn spawn(state: server::AppState) -> String {
    let telemetry = state.telemetry();
    let app = otel::instrument(server::router(state), telemetry);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });
    format!("http://{address}")
}

/// Register a `widgets` resource (`name` string field, `read`/`create`
/// permissions for `user`) and seed one row. Returns the row id.
async fn seed_widget(pool: &PgPool) -> Uuid {
    register_resource(
        pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[
            PermSpec::new("user", "read", &["name"]),
            PermSpec::new("user", "create", &["name"]),
        ],
    )
    .await;

    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    db.insert("widgets", &json!({"name": "Widget One"}))
        .await
        .expect("insert widget row")
        .id
}

#[tokio::test]
async fn a_record_read_emits_one_http_request_metric() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let widget_id = seed_widget(pool).await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(pool.clone()).with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/v1/widgets/{widget_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets/{id} completes");
    assert_eq!(response.status(), 200);

    assert_eq!(
        recorder.counter_total("charter.http.requests"),
        1,
        "exactly one HTTP request should have been recorded"
    );
    // The substituted route — `/v1/widgets/{id}`, not the raw
    // `/v1/{resource}/{id}` template — is what `resource_context` writes
    // into the otel middleware's `RouteOverride` once the resource name is
    // known, and what both the span and this metric report.
    assert_eq!(
        recorder.metric_attr("charter.http.requests", "http.route"),
        Some("/v1/widgets/{id}".to_owned())
    );
    assert_eq!(
        recorder.metric_attr("charter.http.requests", "http.method"),
        Some("GET".to_owned())
    );
    assert_eq!(
        recorder.metric_attr("charter.http.requests", "http.status_code"),
        Some("200".to_owned())
    );
}

#[tokio::test]
async fn a_handler_span_carries_the_charter_attributes() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let widget_id = seed_widget(pool).await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(pool.clone()).with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/v1/widgets/{widget_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets/{id} completes");
    assert_eq!(response.status(), 200);

    // `handlers::records::show` opens `state.telemetry().resource_span(...)`
    // — named `charter.handler.{action}` — around the service call, and
    // tags it with `charter.resource` / `charter.action` (at creation) plus
    // `charter.has_record_id` (explicitly, since `show` has an `id` path
    // param). This span carries a recording sink, so it's fully observable
    // through the `Recorder`.
    let span = recorder
        .span_named("charter.handler.read")
        .expect("resource-handler span recorded");
    assert_eq!(span.attr("charter.resource"), Some("widgets"));
    assert_eq!(span.attr("charter.action"), Some("read"));
    assert_eq!(span.attr("charter.has_record_id"), Some("true"));
    assert_eq!(span.attr("charter.record.found"), Some("true"));

    // `charter.user.role` / `charter.auth.method` are tagged by the
    // `resource_context` middleware on the *active HTTP span* via
    // `Telemetry::current()`, not on the handler span above — so look for
    // them on whichever span the recorder mirrored them onto rather than
    // hard-coding a name. `Recorder::current()` resolves to the most
    // recently opened span, which at middleware time is the HTTP span.
    let tagged = recorder
        .spans()
        .into_iter()
        .find(|s| s.attr("charter.user.role").is_some())
        .expect("some span carries the middleware-tagged attributes");
    assert_eq!(tagged.attr("charter.user.role"), Some("user"));
    assert_eq!(tagged.attr("charter.auth.method"), Some("api_key"));
}

#[tokio::test]
async fn a_missing_record_sets_record_found_false_and_the_error_code() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    register_resource(
        pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "read", &["name"])],
    )
    .await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(pool.clone()).with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let missing_id = Uuid::new_v4();
    let response = reqwest::Client::new()
        .get(format!("{base_url}/v1/widgets/{missing_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets/{id} completes");
    assert_eq!(response.status(), 404);

    let span = recorder
        .span_named("charter.handler.read")
        .expect("resource-handler span recorded");
    assert_eq!(span.attr("charter.record.found"), Some("false"));
    assert_eq!(span.attr("charter.error.code"), Some("NOT_FOUND"));
}

#[tokio::test]
async fn a_list_records_the_response_record_count() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    seed_widget(pool).await;
    // A second row, so the count actually exercises more than the trivial
    // "one seeded row" case.
    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    db.insert("widgets", &json!({"name": "Widget Two"}))
        .await
        .expect("insert second widget row");
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(pool.clone()).with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets completes");
    assert_eq!(response.status(), 200);

    let span = recorder
        .span_named("charter.handler.read")
        .expect("resource-handler span recorded");
    assert_eq!(span.attr("charter.response.record_count"), Some("2"));
}

#[tokio::test]
async fn a_mutation_stamps_trace_context_on_the_dispatched_webhook_job() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    register_resource(
        pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "create", &["name"])],
    )
    .await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    // A webhook matching every event, so the POST below dispatches exactly
    // one `WebhookDeliveryJob` (delivery itself is never drained by this
    // test — we only inspect the row `dispatch_event` enqueued).
    let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool.clone()));
    Webhooks::new(db)
        .create(db::CreateWebhook {
            name: "catch-all".to_owned(),
            url: "http://127.0.0.1:1/unused".to_owned(),
            event_pattern: "*".to_owned(),
            enabled: Some(true),
            headers: None,
            retry_config: None,
            field_ids: None,
        })
        .await
        .expect("create webhook");

    let recorder = Recorder::new();
    let state = server::AppState::new(pool.clone()).with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let body = json!({ "data": { "type": "widgets", "attributes": { "name": "Widget One" } } });
    let response = reqwest::Client::new()
        .post(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .json(&body)
        .send()
        .await
        .expect("POST /v1/widgets completes");
    assert_eq!(response.status(), 201);

    let row = sqlx::query("SELECT payload FROM queue_jobs WHERE job_type = 'webhooks.deliver'")
        .fetch_one(pool)
        .await
        .expect("webhook delivery job row");
    let payload: Value = row.try_get("payload").expect("payload column");
    let trace = payload.get("trace").expect("payload carries a `trace` key");

    // `Recorder::trace_context()` (`crates/otel/src/testing.rs`) delegates
    // to `telemetry::trace_context_from_current`, which returns `None`
    // unless a real OTel SDK/propagator is installed globally — which a
    // `Recorder`-only test never does. So the plumbing this test actually
    // proves is: `WebhookService::dispatch_event` calls
    // `self.telemetry.trace_context()` once and stamps whatever it gets
    // (here, legitimately `None`) onto the `WebhookDeliveryJob`, and that
    // value round-trips through the `queue_jobs.payload` jsonb column via
    // `#[serde(default)] pub trace: Option<otel::TraceContext>`. Exercising
    // a live, non-`None` `traceparent` needs a real `otel::Otel` handle
    // (i.e. `OTEL_EXPORTER_OTLP_ENDPOINT` set), which is out of reach for a
    // Recorder-based integration test.
    assert!(
        trace.is_null(),
        "trace is None end-to-end without a live Otel handle"
    );
}

#[tokio::test]
async fn db_queries_are_counted() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let widget_id = seed_widget(pool).await;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    // `AppState::with_telemetry` rebuilds the `db` port over the native pool
    // with `telemetry` attached via `db::Postgres::with_telemetry`, so the
    // `Database` port chokepoint (not just the HTTP layer) reports `db.*`
    // spans/metrics too.
    let state = server::AppState::new(pool.clone()).with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/v1/widgets/{widget_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets/{id} completes");
    assert_eq!(response.status(), 200);

    assert!(
        recorder.counter_total("charter.db.queries") > 0,
        "at least one db.* query should have been counted for a record read"
    );
}
