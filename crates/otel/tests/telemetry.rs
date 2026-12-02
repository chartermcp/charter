//! Integration tests for the `Telemetry` port — public API only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use otel::testing::Recorder;
use otel::{AuthMethod, DbOperation, DbQueryMetric, HttpRequestMetric, TraceContext};

#[tokio::test]
async fn noop_handle_records_nothing() {
    let telemetry = otel::noop();

    let scope = telemetry.http_span("GET", "/v1/users");
    scope.route("/v1/users/{id}");
    scope.status_code(200);
    scope.auth_method(AuthMethod::Session);
    scope.error("boom", "kaboom");

    let db_scope = telemetry.db_span(DbOperation::Select, Some("users"));
    db_scope.db_rows(5);

    let resource_scope = telemetry.resource_span("show", "users");
    resource_scope.record_found(true);

    telemetry.current().user_role("admin");

    telemetry.record_http_request(&HttpRequestMetric {
        method: "GET",
        route: "/v1/users",
        status: 200,
        duration: Duration::from_millis(5),
    });
    telemetry.record_db_query(&DbQueryMetric {
        operation: DbOperation::Select,
        table: Some("users"),
        duration: Duration::from_millis(1),
    });
    telemetry.add_to_counter("csv.import.rows", 3, &[("resource", "users")]);
    telemetry.record_histogram("csv.import.duration", 12.5, &[]);
    telemetry.set_gauge("queue.depth", 7.0, &[("queue", "webhooks")]);

    assert!(telemetry.trace_context().is_none());
    assert!(!telemetry.capture_sql());

    let linked = telemetry.linked_span(
        "webhooks.deliver",
        &TraceContext {
            traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned(),
            tracestate: None,
        },
    );
    linked.resource("widgets");

    // `Scope::run` is the only async entry point; verify it works on a disabled span.
    let out = scope.run(async { 42 }).await;
    assert_eq!(out, 42);

    telemetry.shutdown();
}

#[test]
fn recorder_captures_http_request_metrics() {
    let recorder = Recorder::new();
    let telemetry = recorder.handle();

    telemetry.record_http_request(&HttpRequestMetric {
        method: "GET",
        route: "/v1/users/{id}",
        status: 200,
        duration: Duration::from_millis(42),
    });

    assert_eq!(recorder.counter_total("charter.http.requests"), 1);

    let durations = recorder.histogram_values("charter.http.request.duration");
    assert_eq!(durations.len(), 1);
    assert!((durations[0] - 42.0).abs() < 0.5);

    assert_eq!(
        recorder
            .metric_attr("charter.http.requests", "http.method")
            .as_deref(),
        Some("GET")
    );
    assert_eq!(
        recorder
            .metric_attr("charter.http.requests", "http.route")
            .as_deref(),
        Some("/v1/users/{id}")
    );
    assert_eq!(
        recorder
            .metric_attr("charter.http.requests", "http.status_code")
            .as_deref(),
        Some("200")
    );
}

#[test]
fn recorder_captures_db_query_metrics() {
    let recorder = Recorder::new();
    let telemetry = recorder.handle();

    telemetry.record_db_query(&DbQueryMetric {
        operation: DbOperation::Insert,
        table: Some("users"),
        duration: Duration::from_millis(7),
    });

    assert_eq!(recorder.counter_total("charter.db.queries"), 1);
    assert_eq!(
        recorder.histogram_values("charter.db.query.duration").len(),
        1
    );
    assert_eq!(
        recorder
            .metric_attr("charter.db.queries", "db.operation")
            .as_deref(),
        Some("insert")
    );
    assert_eq!(
        recorder
            .metric_attr("charter.db.queries", "db.sql.table")
            .as_deref(),
        Some("users")
    );
}

/// A gauge is last-write-wins, unlike a counter or histogram — the recorder
/// must collapse repeated sets to the newest value, not sum or list them.
#[test]
fn recorder_returns_the_most_recently_set_gauge_value() {
    let recorder = Recorder::new();
    let telemetry = recorder.handle();

    telemetry.set_gauge("charter.queue.depth", 12.0, &[("queue", "webhooks")]);
    telemetry.set_gauge("charter.queue.depth", 3.0, &[("queue", "webhooks")]);

    assert_eq!(recorder.gauge_value("charter.queue.depth"), Some(3.0));
}

#[test]
fn gauge_value_is_none_for_a_name_that_was_never_set() {
    let recorder = Recorder::new();
    recorder.handle().set_gauge("charter.queue.depth", 1.0, &[]);

    assert_eq!(recorder.gauge_value("charter.pool.idle"), None);
}

/// Gauges must not leak into the counter/histogram/span accessors, but must
/// be reachable from `metric_attr` the way the other two instruments are.
#[test]
fn gauges_are_queryable_by_attribute_and_absent_from_other_accessors() {
    let recorder = Recorder::new();
    recorder
        .handle()
        .set_gauge("charter.queue.depth", 9.0, &[("queue", "webhooks")]);

    assert_eq!(
        recorder
            .metric_attr("charter.queue.depth", "queue")
            .as_deref(),
        Some("webhooks")
    );
    assert_eq!(recorder.counter_total("charter.queue.depth"), 0);
    assert_eq!(
        recorder.histogram_values("charter.queue.depth"),
        Vec::<f64>::new()
    );
    assert_eq!(recorder.spans().len(), 0);
    assert_eq!(recorder.events().len(), 1);
}

#[test]
fn scope_setters_land_on_the_recorded_span() {
    let recorder = Recorder::new();
    let telemetry = recorder.handle();

    let scope = telemetry.http_span("GET", "/v1/users/{id}");
    scope.route("/v1/users/{id}");
    scope.status_code(404);
    scope.record_found(false);
    scope.error_code("NOT_FOUND");

    let span = recorder
        .span_named("GET /v1/users/{id}")
        .expect("span should have been recorded");
    assert_eq!(span.attr("http.method"), Some("GET"));
    assert_eq!(span.attr("http.route"), Some("/v1/users/{id}"));
    assert_eq!(span.attr("http.status_code"), Some("404"));
    assert_eq!(span.attr("charter.record.found"), Some("false"));
    assert_eq!(span.attr("charter.error.code"), Some("NOT_FOUND"));
}

#[test]
fn resource_span_is_named_for_the_action() {
    let recorder = Recorder::new();
    let telemetry = recorder.handle();

    let scope = telemetry.resource_span("update", "users");
    scope.has_record_id(true);

    let span = recorder
        .span_named("charter.handler.update")
        .expect("span should have been recorded");
    assert_eq!(span.attr("charter.action"), Some("update"));
    assert_eq!(span.attr("charter.resource"), Some("users"));
    assert_eq!(span.attr("charter.has_record_id"), Some("true"));
}

#[test]
fn trace_context_round_trips_through_serde() {
    let cx = TraceContext {
        traceparent: "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned(),
        tracestate: Some("vendor=value".to_owned()),
    };

    let json = serde_json::to_string(&cx).expect("serialize");
    let round_tripped: TraceContext = serde_json::from_str(&json).expect("deserialize");

    assert_eq!(round_tripped, cx);
    assert_eq!(
        round_tripped.trace_id(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    assert_eq!(round_tripped.span_id(), Some("00f067aa0ba902b7"));
}

/// `Telemetry::current()` is how middleware enriches a span it did not open
/// (e.g. `charter.user.role` / `charter.auth.method`); the recorder must
/// mirror those onto a queryable span or the attributes look untested.
#[test]
fn current_enriches_the_most_recently_opened_span() {
    let recorder = Recorder::new();
    let telemetry = recorder.handle();

    let _http = telemetry.http_span("GET", "/v1/{resource}/{id}");
    telemetry
        .current()
        .user_role("admin")
        .auth_method(AuthMethod::ApiKey)
        .route("/v1/users/{id}");

    let span = recorder
        .span_named("GET /v1/{resource}/{id}")
        .expect("http span should have been recorded");
    assert_eq!(span.attr("charter.user.role"), Some("admin"));
    assert_eq!(span.attr("charter.auth.method"), Some("api_key"));
    // A later `route()` overwrites the opened value, letting middleware swap
    // in the resource-substituted route.
    assert_eq!(span.attr("http.route"), Some("/v1/users/{id}"));
}
