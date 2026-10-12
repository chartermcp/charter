//! Integration coverage for the `otel` wiring: HTTP request metrics, resource-handler
//! span attributes, error-code tagging, and webhook trace-context stamping. Uses
//! `otel::testing::Recorder` instead of a live OTLP collector. Stays in this crate
//! because it needs crate-private `AppState::with_telemetry`.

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

use kernel::db::{Database, Webhooks};
use otel::testing::Recorder;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::Row;
use tokio::net::TcpListener;
use uuid::Uuid;

use common::{
    FieldSpec, PermSpec, mint_api_key, register_resource, seed_admin_key, seed_user, start_db,
};

/// These tests serve on an ephemeral loopback port, so the built-in development
/// signing key is available without `COOKIE_SIGNING_KEY` in the environment.
const LOCAL_PROFILE: server::RuntimeProfile = server::RuntimeProfile {
    app_env: server::AppEnv::Test,
    loopback_bind: true,
};

/// Boot `state`'s router wrapped with `otel::instrument` (the layer `Server::run` applies
/// outermost) on an ephemeral port, and return its base URL. Plain `server::router(state)`
/// never runs the otel HTTP middleware.
async fn spawn(state: server::AppState) -> String {
    serve(otel::instrument(
        server::router(state.clone()),
        state.telemetry(),
    ))
    .await
}

/// As [`spawn`], but with the admin-gated `/registry` registry CRUD merged in — the
/// only subtree that exercises `require_admin`.
async fn spawn_with_registry(state: server::AppState) -> String {
    let app = server::router(state.clone()).merge(server::registry_router(state.clone()));
    serve(otel::instrument(app, state.telemetry())).await
}

async fn serve(app: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        // `with_connect_info` mirrors `charter serve`'s wiring: the sign-in
        // handler throttles on the real peer address via `ConnectInfo`.
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("axum::serve");
    });
    format!("http://{address}")
}

/// Register a `widgets` resource (`name` field, `read`/`create` perms for `user`) and
/// seed one row. Returns the row id.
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

    let db: Arc<dyn Database> = Arc::new(kernel::db::Postgres::new(pool.clone()));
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
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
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
    // The substituted route (`/v1/widgets/{id}`), not the raw template, is what
    // `resource_context` writes into `RouteOverride` once the resource is known.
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
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/v1/widgets/{widget_id}"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /v1/widgets/{id} completes");
    assert_eq!(response.status(), 200);

    // `kernel::v1 handlers::show` opens a `charter.handler.{action}` span tagged with
    // `charter.resource`/`charter.action` plus `charter.has_record_id` (since `show`
    // takes an id path param).
    let span = recorder
        .span_named("charter.handler.read")
        .expect("resource-handler span recorded");
    assert_eq!(span.attr("charter.resource"), Some("widgets"));
    assert_eq!(span.attr("charter.action"), Some("read"));
    assert_eq!(span.attr("charter.has_record_id"), Some("true"));
    assert_eq!(span.attr("charter.record.found"), Some("true"));

    // `charter.user.role`/`charter.auth.method` are tagged on the *active HTTP span* via
    // `Telemetry::current()`, not the handler span above — search `spans()` rather than
    // hard-coding a name.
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
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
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
    assert_eq!(span.attr("charter.error.code"), Some("not_found"));
}

#[tokio::test]
async fn a_list_records_the_response_record_count() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    seed_widget(pool).await;
    // Second row, so the count exercises more than the trivial single-row case.
    let db: Arc<dyn Database> = Arc::new(kernel::db::Postgres::new(pool.clone()));
    db.insert("widgets", &json!({"name": "Widget Two"}))
        .await
        .expect("insert second widget row");
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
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

    // Webhook matching every event, so the POST below dispatches exactly one
    // `WebhookDeliveryJob` (delivery itself is never drained here).
    let db: Arc<dyn Database> = Arc::new(kernel::db::Postgres::new(pool.clone()));
    Webhooks::new(db)
        .create(kernel::db::CreateWebhook {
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
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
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

    let row =
        sqlx::query("SELECT payload FROM metadata_queue_jobs WHERE job_type = 'webhooks.deliver'")
            .fetch_one(pool)
            .await
            .expect("webhook delivery job row");
    let payload: Value = row.try_get("payload").expect("payload column");
    let trace = payload.get("trace").expect("payload carries a `trace` key");

    // `Recorder::trace_context()` returns `None` without a live OTel SDK/propagator, so
    // this only proves `dispatch_event` calls `telemetry.trace_context()` once and the
    // (here `None`) value round-trips through `queue_jobs.payload`. A live `traceparent`
    // needs a real `otel::Otel` handle (`OTEL_EXPORTER_OTLP_ENDPOINT` set).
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
    // `with_telemetry` rebuilds both `db` and `ledger` ports, so storage (not just HTTP)
    // reports `db.*` spans/metrics too.
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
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

/// Regression guard: `with_telemetry` must instrument `ledger` as well as `db`.
/// `Ledger::append` opens its own `db.insert` span tagged `db.sql.table = "ledger"`.
#[tokio::test]
async fn an_audited_mutation_emits_a_ledger_db_span() {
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

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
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

    // Both `kernel::db::Postgres` and `kernel::ledger::PostgresLedger` emit `db.insert` spans, so key
    // off `db.sql.table` rather than the span name.
    let ledger_span = recorder
        .spans()
        .into_iter()
        .find(|s| s.name() == "db.insert" && s.attr("db.sql.table") == Some("ledger"))
        .expect("the ledger append opened its own db.insert span");
    assert_eq!(ledger_span.attr("db.system"), Some("postgresql"));
    assert_eq!(ledger_span.attr("db.operation"), Some("insert"));
    assert_eq!(
        ledger_span.attr("db.response.rows"),
        Some("1"),
        "the append inserted exactly one audit row"
    );

    // `metric_attr` reports only the *first* event of a given name, and that's the
    // resource lookup — so scan the full event list for the ledger's own counter.
    let ledger_queries = recorder
        .events()
        .into_iter()
        .filter(|e| match e {
            otel::testing::Event::Counter { name, attrs, .. } => {
                name == "charter.db.queries"
                    && attrs
                        .iter()
                        .any(|(k, v)| k == "db.sql.table" && v == "ledger")
            }
            otel::testing::Event::Histogram { .. }
            | otel::testing::Event::Gauge { .. }
            | otel::testing::Event::Span { .. } => false,
        })
        .count();
    assert_eq!(
        ledger_queries, 1,
        "the ledger append counted exactly one charter.db.queries"
    );
}

// Handler adoption beyond `records.rs`: the `metadata` and `auth` planes, plus the
// `require_admin` gate — all three were uninstrumented before.

#[tokio::test]
async fn a_registry_create_opens_a_handler_span_tagged_resources() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let bearer = format!("Bearer {}", seed_admin_key(pool).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn_with_registry(state).await;

    let response = reqwest::Client::new()
        .post(format!("{base_url}/registry/resources"))
        .header("Authorization", &bearer)
        .json(&json!({ "name": "gadgets", "enabled": true }))
        .send()
        .await
        .expect("POST /registry/resources completes");
    assert_eq!(response.status(), 201);

    let span = recorder
        .span_named("charter.handler.create")
        .expect("registry create opened a handler span");
    assert_eq!(span.attr("charter.resource"), Some("resources"));
    assert_eq!(span.attr("charter.action"), Some("create"));
}

/// An admin `POST /registry/resources` appends one `resource.created` row
/// whose subject is that admin.
#[tokio::test]
async fn an_admin_registry_create_appends_resource_created_for_that_admin() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let bearer = format!("Bearer {}", seed_admin_key(pool).await);

    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base_url = spawn_with_registry(state).await;

    let response = reqwest::Client::new()
        .post(format!("{base_url}/registry/resources"))
        .header("Authorization", &bearer)
        .json(&json!({ "name": "ledger_widgets", "enabled": true }))
        .send()
        .await
        .expect("POST /registry/resources completes");
    assert_eq!(response.status(), 201);

    let count: i64 = sqlx::query_scalar(
        r"
        SELECT COUNT(*)
        FROM metadata_ledger AS ledger
        JOIN metadata_users AS users ON ledger.subject->>'id' = users.id::text
        WHERE ledger.action = 'resource.created'
          AND ledger.subject->>'type' = 'admin'
          AND users.name = 'Telemetry Admin'
          AND ledger.context->>'source' = 'http'
        ",
    )
    .fetch_one(pool)
    .await
    .expect("count resource.created rows");
    assert_eq!(count, 1);
}

/// The `charter.error.code` a failed `metadata` handler tags must match the JSON:API
/// body's error code — that shared classification is the point of `HandlerErrorCode`.
#[tokio::test]
async fn a_registry_not_found_tags_the_wire_error_code_on_the_span() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let bearer = format!("Bearer {}", seed_admin_key(pool).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn_with_registry(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/registry/resources/{}", Uuid::new_v4()))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /registry/resources/{id} completes");
    assert_eq!(response.status(), 404);

    let body: Value = response.json().await.expect("json body");
    let wire_code = body["errors"][0]["code"]
        .as_str()
        .expect("error code in body");
    assert_eq!(wire_code, "not_found");

    let span = recorder
        .span_named("charter.handler.read")
        .expect("registry get opened a handler span");
    assert_eq!(span.attr("charter.error.code"), Some(wire_code));
    assert_eq!(span.attr("exception.type"), Some(wire_code));
}

#[tokio::test]
async fn a_failed_sign_in_tags_the_auth_span_with_its_error_code() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .post(format!("{base_url}/api/auth/sign-in/email"))
        .json(&json!({ "email": "nobody@example.com", "password": "wrong-password" }))
        .send()
        .await
        .expect("POST /api/auth/sign-in/email completes");
    assert_eq!(response.status(), 401);

    let body: Value = response.json().await.expect("json body");
    let wire_code = body["errors"][0]["code"]
        .as_str()
        .expect("error code in body");
    assert_eq!(wire_code, "invalid_credentials");

    let span = recorder
        .span_named("charter.handler.sign_in")
        .expect("sign_in opened a handler span");
    assert_eq!(span.attr("charter.resource"), Some("auth"));
    assert_eq!(span.attr("charter.error.code"), Some(wire_code));
    assert_eq!(span.attr("exception.type"), Some(wire_code));
}

/// `kernel::v1 handlers` tags its spans by hand rather than through
/// `HandlerErrorCode`, so the same wire-code invariant needs its own guard on
/// the data plane — here over a `409` the shared database mapper produces.
#[tokio::test]
async fn a_data_plane_conflict_tags_the_wire_error_code_on_the_span() {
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
    // A unique index on the jsonb key, so a second POST of the same name is a
    // constraint violation rather than a second row.
    sqlx::query(sqlx::AssertSqlSafe(
        r#"CREATE UNIQUE INDEX widgets_name_uniq ON "widgets" ((data->>'name'))"#.to_owned(),
    ))
    .execute(pool)
    .await
    .expect("create unique index");

    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn(state).await;

    let body = json!({ "data": { "type": "widgets", "attributes": { "name": "Only One" } } });
    let client = reqwest::Client::new();
    let first = client
        .post(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .json(&body)
        .send()
        .await
        .expect("first create");
    assert_eq!(first.status(), 201);

    let second = client
        .post(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .json(&body)
        .send()
        .await
        .expect("duplicate create");
    assert_eq!(second.status(), 409);

    let resp_body: Value = second.json().await.expect("json body");
    let wire_code = resp_body["errors"][0]["code"]
        .as_str()
        .expect("error code in body");
    assert_eq!(wire_code, "conflict");
    let detail = resp_body["errors"][0]["detail"]
        .as_str()
        .unwrap_or_default();
    assert!(
        detail.contains("name") && !detail.contains("Only One"),
        "column named, value omitted: {detail}"
    );

    let span = recorder
        .spans()
        .into_iter()
        .rev()
        .find(|s| s.name() == "charter.handler.create")
        .expect("create opened a handler span");
    assert_eq!(span.attr("charter.error.code"), Some(wire_code));
    assert_eq!(span.attr("exception.type"), Some(wire_code));
}

#[tokio::test]
async fn require_admin_tags_the_http_span_with_the_credential_and_role() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let bearer = format!("Bearer {}", seed_admin_key(pool).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn_with_registry(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/registry/resources"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /registry/resources completes");
    assert_eq!(response.status(), 200);

    // `require_admin` tags via `Telemetry::current()`, which resolves to the HTTP span
    // since the gate runs before any handler span opens — assert against `spans()`
    // rather than a name.
    let tagged = recorder
        .spans()
        .into_iter()
        .find(|s| s.attr("charter.auth.method").is_some())
        .expect("require_admin tagged some span with the auth method");
    assert_eq!(tagged.attr("charter.auth.method"), Some("api_key"));
    assert_eq!(tagged.attr("charter.user.role"), Some("admin"));
}

/// A rejected data-plane credential must never reach a registry handler, so no
/// `charter.handler.*` span should exist for the request. The status is 401
/// rather than 403: an API key is not an under-privileged operator, it is not an
/// operator at all.
#[tokio::test]
async fn a_non_admin_rejection_opens_no_handler_span() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let recorder = Recorder::new();
    let state = server::AppState::new(kernel::db::Pool::Postgres(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env")
        .with_telemetry(recorder.handle());
    let base_url = spawn_with_registry(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base_url}/registry/resources"))
        .header("Authorization", &bearer)
        .send()
        .await
        .expect("GET /registry/resources completes");
    assert_eq!(response.status(), 401);

    assert!(
        !recorder
            .spans()
            .iter()
            .any(|s| s.name().starts_with("charter.handler.")),
        "a rejected credential must short-circuit before any handler span opens"
    );
}
