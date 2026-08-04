//! W3C trace-context propagation against a *real* SDK.
//!
//! Its own test binary on purpose: [`OtelBuilder::install_tracing_subscriber`]
//! installs a process-global subscriber via `try_init`, so it can only win
//! once per process. Sharing a binary with the `Recorder` tests would make
//! whichever ran first decide the outcome.
//!
//! This is the only coverage that exercises the real propagator. The
//! `Recorder` returns `None` from `trace_context()` — it has no SDK behind it
//! — so the server-side webhook test can only prove the plumbing carries
//! whatever it is handed. Without this file, nothing would catch
//! `trace_context()`/`continue_from` silently never producing a traceparent,
//! which is the entire point of propagating context to the queue.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use otel::{Handle, TraceContext};

/// Build a real SDK handle. No collector needs to be listening: the tonic
/// OTLP exporters connect lazily, and every span here is dropped at export
/// time rather than asserted on the wire.
fn real_handle() -> Handle {
    let otel = otel::Otel::builder()
        .service_name("charter-propagation-test")
        .disable_metrics()
        .disable_logs()
        .install_tracing_subscriber()
        .build()
        .expect("build a real Otel handle");
    Arc::new(otel)
}

#[tokio::test]
async fn a_real_handle_produces_a_traceparent_inside_a_span_and_links_back_to_it() {
    let telemetry = real_handle();

    // Outside any span there is nothing to propagate.
    assert!(
        telemetry.trace_context().is_none(),
        "no active span should yield no trace context"
    );

    let captured: TraceContext = telemetry
        .http_span("POST", "/v1/widgets")
        .in_scope(|| telemetry.trace_context())
        .expect("an active sampled span yields a trace context");

    // Shape per the W3C spec: `00-<32 hex trace id>-<16 hex span id>-<flags>`.
    let trace_id = captured.trace_id().expect("traceparent carries a trace id");
    let span_id = captured.span_id().expect("traceparent carries a span id");
    assert_eq!(trace_id.len(), 32, "trace id: {trace_id}");
    assert_eq!(span_id.len(), 16, "span id: {span_id}");
    assert!(trace_id.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(span_id.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(
        trace_id, "00000000000000000000000000000000",
        "an all-zero trace id means the span was never recorded"
    );

    // The queue-hop rehydration: a worker in another process opens a
    // `linked_span` from the carried context. It must join the *same* trace
    // with a *different* span id — a child, not a duplicate of the original.
    let rejoined: TraceContext = telemetry
        .linked_span("webhooks.deliver", &captured)
        .in_scope(|| telemetry.trace_context())
        .expect("the linked span yields a trace context");

    assert_eq!(
        rejoined.trace_id(),
        Some(trace_id),
        "linked_span must join the originating trace, not start a new one"
    );
    assert_ne!(
        rejoined.span_id(),
        Some(span_id),
        "the linked span should be a child, not the same span"
    );

    // A span opened *without* the carried context must NOT land in that
    // trace — otherwise the assertion above would pass even if linking were
    // a no-op and every span in the process shared one trace id.
    let unlinked = telemetry
        .resource_span("create", "widgets")
        .in_scope(|| telemetry.trace_context())
        .expect("an unlinked span still yields a trace context");
    assert_ne!(
        unlinked.trace_id(),
        Some(trace_id),
        "an unlinked span must start its own trace, or the link test proves nothing"
    );

    telemetry.shutdown();
}
