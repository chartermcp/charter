//! Fluent OpenTelemetry wrapper for charter.
//!
//! Build a handle once at startup and pass it (or clones — it's an `Arc`
//! underneath) anywhere you want to emit metrics, spans, or apply HTTP
//! middleware.
//!
//! ```no_run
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

use axum::Router;
use axum::middleware::from_fn_with_state;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::trace::Tracer as SdkTracer;

mod builder;
mod error;
mod metrics;
mod middleware;
mod shutdown;
mod spans;

pub use builder::OtelBuilder;
pub use error::Error;
pub use metrics::{CounterBuilder, GaugeBuilder, HistogramBuilder};
pub use spans::SpanBuilder;

use crate::metrics::MetricRegistry;
use crate::shutdown::ShutdownHandle;

/// Clone-able handle to the configured OpenTelemetry SDK. Cheap to pass
/// around — under the hood it's an `Arc` over the meter and tracer.
#[derive(Clone)]
pub struct Otel {
    inner: Arc<Inner>,
}

struct Inner {
    service_name: String,
    tracer: SdkTracer,
    metrics: Arc<MetricRegistry>,
    shutdown: ShutdownHandle,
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
    ) -> Self {
        let metrics = MetricRegistry::new(meter_provider, &service_name);
        Self {
            inner: Arc::new(Inner {
                service_name,
                tracer,
                metrics,
                shutdown,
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

    /// Wrap an axum router with HTTP auto-instrumentation. Records a span,
    /// `http.server.request.count` counter, and `http.server.request.duration`
    /// histogram per request, tagged with method, route, and status code.
    ///
    /// ```no_run
    /// # use axum::Router;
    /// # async fn build(otel: otel::Otel) -> Router {
    /// otel.instrument(Router::new())
    /// # }
    /// ```
    pub fn instrument<S>(&self, router: Router<S>) -> Router<S>
    where
        S: Clone + Send + Sync + 'static,
    {
        router.layer(from_fn_with_state(self.clone(), middleware::instrument))
    }

    /// Flush spans, metrics, and logs. Call before process exit.
    pub fn shutdown(&self) {
        self.inner.shutdown.shutdown();
    }
}

/// Re-export the official OpenTelemetry crates so callers don't need to
/// pull them in directly when they want to author advanced instrumentation.
pub mod sdk {
    pub use opentelemetry;
    pub use opentelemetry_sdk;
    pub use opentelemetry_semantic_conventions as semconv;
}
