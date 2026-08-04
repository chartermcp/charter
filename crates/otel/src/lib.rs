//! Fluent OpenTelemetry wrapper for charter.
//!
//! Build a handle once at startup and pass it (or clones — it's an `Arc`
//! underneath) anywhere you want to emit metrics, spans, or apply HTTP
//! middleware.
//!
//! ```no_run
//! use otel::Telemetry as _;
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let otel = otel::Otel::builder()
//!     .service_name("charter")
//!     .service_version(env!("CARGO_PKG_VERSION"))
//!     .otlp_endpoint_from_env()
//!     .install_tracing_subscriber()
//!     .build()?;
//!
//! otel.counter("orders.created").attr("region", "us-east-1").inc();
//!
//! otel.shutdown();
//! # Ok(()) }
//! ```
//!
//! Most call sites outside this crate should not talk to `Otel` directly —
//! depend on the object-safe [`Telemetry`] trait instead (a [`Handle`] is
//! an `Arc<dyn Telemetry>`), and use [`noop`] or
//! [`testing::Recorder`] where a live collector isn't available.
//!
//! See the crate README for the full surface.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

use std::sync::Arc;

use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::trace::Tracer as SdkTracer;

mod builder;
mod error;
mod internal;
mod metrics;
#[cfg(feature = "axum")]
mod middleware;
mod shutdown;
mod spans;
mod telemetry;
pub mod testing;

pub use builder::OtelBuilder;
pub use error::Error;
pub use metrics::{CounterBuilder, GaugeBuilder, HistogramBuilder};
#[cfg(feature = "axum")]
pub use middleware::RouteOverride;
pub use spans::SpanBuilder;
pub use telemetry::{
    AuthMethod, DbOperation, DbQueryMetric, Handle, HttpRequestMetric, Noop, Scope, Telemetry,
    TraceContext, noop,
};

use crate::metrics::MetricRegistry;
use crate::shutdown::ShutdownHandle;

/// Clone-able handle to the configured OpenTelemetry SDK. Cheap to pass
/// around — under the hood it's an `Arc` over the meter and tracer.
///
/// Implements [`Telemetry`] so it can be stored as a [`Handle`]
/// (`Arc<dyn Telemetry>`) anywhere the object-safe trait is expected. The
/// inherent `counter`/`histogram`/`gauge`/`span` methods remain for
/// advanced, ad-hoc instrumentation.
#[derive(Clone)]
pub struct Otel {
    inner: Arc<Inner>,
}

struct Inner {
    service_name: String,
    tracer: SdkTracer,
    metrics: Arc<MetricRegistry>,
    shutdown: ShutdownHandle,
    capture_sql: bool,
}

impl std::fmt::Debug for Otel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `SdkTracer`/`SdkMeterProvider` aren't meaningfully `Debug`-able,
        // so print the one field that identifies the handle.
        f.debug_struct("Otel")
            .field("service_name", &self.inner.service_name)
            .finish()
    }
}

impl Otel {
    /// Start the fluent installer.
    pub fn builder() -> OtelBuilder {
        OtelBuilder::default()
    }

    pub(crate) fn new(
        service_name: String,
        tracer: SdkTracer,
        meter_provider: &SdkMeterProvider,
        shutdown: ShutdownHandle,
        capture_sql: bool,
    ) -> Self {
        let metrics = MetricRegistry::new(meter_provider, &service_name);
        Self {
            inner: Arc::new(Inner {
                service_name,
                tracer,
                metrics,
                shutdown,
                capture_sql,
            }),
        }
    }

    /// The configured `service.name` value.
    pub fn service_name(&self) -> &str {
        &self.inner.service_name
    }

    /// Begin a counter measurement.
    pub fn counter(&self, name: &'static str) -> CounterBuilder {
        CounterBuilder::new(Arc::clone(&self.inner.metrics), name)
    }

    /// Begin a histogram measurement.
    pub fn histogram(&self, name: &'static str) -> HistogramBuilder {
        HistogramBuilder::new(Arc::clone(&self.inner.metrics), name)
    }

    /// Begin a gauge measurement.
    pub fn gauge(&self, name: &'static str) -> GaugeBuilder {
        GaugeBuilder::new(Arc::clone(&self.inner.metrics), name)
    }

    /// Begin building a span.
    #[allow(clippy::unused_self)] // intentional: keeps the fluent API consistent with counter/histogram/gauge and reserves room for per-instance behavior
    pub fn span(&self, name: &'static str) -> SpanBuilder {
        SpanBuilder::new(name)
    }

    /// Direct access to the configured `OTel` tracer for callers that need to
    /// build spans imperatively (rare; prefer [`Otel::span`]).
    pub fn tracer(&self) -> &SdkTracer {
        &self.inner.tracer
    }
}

impl Telemetry for Otel {
    fn http_span(&self, method: &str, route: &str) -> Scope {
        let scope = Scope::new(telemetry::dynamic_span(&format!("{method} {route}")));
        telemetry::tag_http_span(&scope, method, route);
        scope
    }

    fn resource_span(&self, action: &str, resource: &str) -> Scope {
        let scope = Scope::new(telemetry::dynamic_span(&format!(
            "charter.handler.{action}"
        )));
        telemetry::tag_resource_span(&scope, action, resource);
        scope
    }

    fn db_span(&self, op: DbOperation, table: Option<&str>) -> Scope {
        let scope = Scope::new(telemetry::dynamic_span(op.span_name()));
        telemetry::tag_db_span(&scope, op, table);
        scope
    }

    fn current(&self) -> Scope {
        Scope::new(tracing::Span::current())
    }

    fn record_http_request(&self, m: &HttpRequestMetric<'_>) {
        let attrs = telemetry::http_request_attrs(m);
        let borrowed: Vec<(&'static str, &str)> =
            attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.add_to_counter(telemetry::METRIC_HTTP_REQUESTS, 1, &borrowed);
        self.record_histogram(
            telemetry::METRIC_HTTP_REQUEST_DURATION,
            telemetry::duration_ms(m.duration),
            &borrowed,
        );
    }

    fn record_db_query(&self, m: &DbQueryMetric<'_>) {
        let attrs = telemetry::db_query_attrs(m);
        let borrowed: Vec<(&'static str, &str)> =
            attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.add_to_counter(telemetry::METRIC_DB_QUERIES, 1, &borrowed);
        self.record_histogram(
            telemetry::METRIC_DB_QUERY_DURATION,
            telemetry::duration_ms(m.duration),
            &borrowed,
        );
    }

    fn add_to_counter(&self, name: &'static str, n: u64, attrs: &[(&'static str, &str)]) {
        let mut builder = self.counter(name);
        for (key, value) in attrs {
            builder = builder.attr(key, (*value).to_owned());
        }
        builder.add(n);
    }

    fn record_histogram(&self, name: &'static str, v: f64, attrs: &[(&'static str, &str)]) {
        let mut builder = self.histogram(name);
        for (key, value) in attrs {
            builder = builder.attr(key, (*value).to_owned());
        }
        builder.record(v);
    }

    fn trace_context(&self) -> Option<TraceContext> {
        telemetry::trace_context_from_current()
    }

    fn linked_span(&self, name: &str, cx: &TraceContext) -> Scope {
        Scope::new(telemetry::build_linked_span(name, cx))
    }

    fn capture_sql(&self) -> bool {
        self.inner.capture_sql
    }

    fn shutdown(&self) {
        self.inner.shutdown.shutdown();
    }
}

/// Wrap an axum router with HTTP auto-instrumentation.
///
/// Works with any [`Telemetry`] [`Handle`] — including [`noop`] or a
/// [`testing::Recorder`]. Records a span (see [`Telemetry::http_span`]) and
/// emits [`Telemetry::record_http_request`] per request.
///
/// ```no_run
/// # use axum::Router;
/// # fn build(telemetry: otel::Handle) -> Router {
/// otel::instrument(Router::new(), telemetry)
/// # }
/// ```
#[cfg(feature = "axum")]
pub fn instrument<S>(router: axum::Router<S>, telemetry: Handle) -> axum::Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    router.layer(axum::middleware::from_fn_with_state(
        telemetry,
        middleware::instrument,
    ))
}

/// Re-export the official OpenTelemetry crates so callers don't need to
/// pull them in directly when they want to author advanced instrumentation.
pub mod sdk {
    pub use opentelemetry;
    pub use opentelemetry_sdk;
    pub use opentelemetry_semantic_conventions as semconv;
}
