//! Fluent installer for the OpenTelemetry SDK.
//!
//! Constructs a [`crate::Otel`] handle by initializing the trace, metric, and
//! log providers, wiring them up to OTLP exporters pointed at a collector,
//! and optionally installing a `tracing` subscriber that bridges
//! `tracing::info!` / `error!` / spans into `OTel`.

use std::env;
use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::global;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{LogExporter, MetricExporter, SpanExporter, WithExportConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
use tracing_opentelemetry::{MetricsLayer, OpenTelemetryLayer};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::{Layer as _, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

use crate::Otel;
use crate::error::Error;
use crate::internal::{self, ExportFailureReporter};
use crate::shutdown::ShutdownHandle;

const DEFAULT_OTLP_ENDPOINT: &str = "http://localhost:4317";
const DEFAULT_SERVICE_NAME: &str = "unknown_service";
const DEFAULT_METRIC_EXPORT_INTERVAL: Duration = Duration::from_secs(10);

/// Environment variable that opt-in enables recording `db.query.text` on
/// database spans. Read once by [`OtelBuilder::build`]; accepts `1`,
/// `true`, `on`, or `yes` case-insensitively.
const CAPTURE_SQL_ENV: &str = "CHARTER_OTEL_CAPTURE_SQL";

/// Chainable installer for the OpenTelemetry SDK. Build with
/// [`crate::Otel::builder`].
pub struct OtelBuilder {
    service_name: String,
    service_version: Option<String>,
    endpoint: String,
    sampling_ratio: f64,
    resource_attrs: Vec<KeyValue>,
    metric_export_interval: Duration,
    install_subscriber: bool,
    env_filter: Option<String>,
    metrics_enabled: bool,
    logs_enabled: bool,
    capture_sql: Option<bool>,
}

impl Default for OtelBuilder {
    fn default() -> Self {
        Self {
            service_name: DEFAULT_SERVICE_NAME.to_owned(),
            service_version: None,
            endpoint: DEFAULT_OTLP_ENDPOINT.to_owned(),
            sampling_ratio: 1.0,
            resource_attrs: Vec::new(),
            metric_export_interval: DEFAULT_METRIC_EXPORT_INTERVAL,
            install_subscriber: false,
            env_filter: None,
            metrics_enabled: true,
            logs_enabled: true,
            capture_sql: None,
        }
    }
}

impl OtelBuilder {
    /// Set the `service.name` resource attribute. Required.
    #[must_use]
    pub fn service_name(mut self, name: impl Into<String>) -> Self {
        self.service_name = name.into();
        self
    }

    /// Set the `service.version` resource attribute.
    #[must_use]
    pub fn service_version(mut self, version: impl Into<String>) -> Self {
        self.service_version = Some(version.into());
        self
    }

    /// Override the OTLP gRPC endpoint. Defaults to `http://localhost:4317`.
    #[must_use]
    pub fn otlp_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    /// Read the OTLP endpoint from `OTEL_EXPORTER_OTLP_ENDPOINT`, falling
    /// back to the default if unset.
    #[must_use]
    pub fn otlp_endpoint_from_env(mut self) -> Self {
        if let Ok(endpoint) = env::var("OTEL_EXPORTER_OTLP_ENDPOINT") {
            self.endpoint = endpoint;
        }
        self
    }

    /// Set the head sampler ratio. `1.0` records every span; `0.0` drops
    /// every span. Defaults to `1.0`.
    #[must_use]
    pub const fn sampling_ratio(mut self, ratio: f64) -> Self {
        self.sampling_ratio = ratio;
        self
    }

    /// Attach an additional resource attribute (e.g. `deployment.environment`).
    #[must_use]
    pub fn resource_attr(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.resource_attrs.push(KeyValue::new(key, value.into()));
        self
    }

    /// Override the metric export interval. Defaults to 10s.
    #[must_use]
    pub const fn metric_export_interval(mut self, interval: Duration) -> Self {
        self.metric_export_interval = interval;
        self
    }

    /// Install a global `tracing` subscriber that combines a stdout `fmt`
    /// layer with the `OTel` bridge. The filter is read from the `RUST_LOG`
    /// env var (default: `info`).
    #[must_use]
    pub const fn install_tracing_subscriber(mut self) -> Self {
        self.install_subscriber = true;
        self
    }

    /// Override the `RUST_LOG`-style filter applied to the installed
    /// subscriber. Has no effect unless `install_tracing_subscriber()` was
    /// called.
    #[must_use]
    pub fn env_filter(mut self, filter: impl Into<String>) -> Self {
        self.env_filter = Some(filter.into());
        self
    }

    /// Skip the OTLP metrics exporter. Calls to `otel.counter(...)` etc.
    /// still type-check and run, but record into a no-op meter provider.
    /// Use this when your backend (e.g. Jaeger v2 with default config) only
    /// accepts traces and would log `Unimplemented` errors otherwise.
    #[must_use]
    pub const fn disable_metrics(mut self) -> Self {
        self.metrics_enabled = false;
        self
    }

    /// Skip the OTLP log exporter and the `tracing` → `OTel` log bridge.
    /// Stdout `fmt` logging via the installed subscriber is unaffected.
    /// Use this when your backend doesn't accept logs (e.g. Jaeger v2 with
    /// default config).
    #[must_use]
    pub const fn disable_logs(mut self) -> Self {
        self.logs_enabled = false;
        self
    }

    /// Force whether `db.query.text` may be recorded on database spans,
    /// overriding the `CHARTER_OTEL_CAPTURE_SQL` environment variable.
    #[must_use]
    pub const fn capture_sql(mut self, enabled: bool) -> Self {
        self.capture_sql = Some(enabled);
        self
    }

    /// Finalize the configuration and start the SDK.
    pub fn build(self) -> Result<Otel, Error> {
        if !(0.0..=1.0).contains(&self.sampling_ratio) {
            return Err(Error::InvalidSamplingRatio(self.sampling_ratio));
        }
        if self.endpoint.is_empty() {
            return Err(Error::InvalidEndpoint {
                endpoint: self.endpoint,
                reason: "endpoint must not be empty".to_owned(),
            });
        }

        global::set_text_map_propagator(TraceContextPropagator::new());

        let resource = build_resource(
            &self.service_name,
            self.service_version.as_deref(),
            &self.resource_attrs,
        );

        let tracer_provider =
            build_tracer_provider(&self.endpoint, self.sampling_ratio, resource.clone())?;
        let meter_provider = if self.metrics_enabled {
            build_meter_provider(
                &self.endpoint,
                self.metric_export_interval,
                resource.clone(),
            )?
        } else {
            // No reader attached → instruments are still created but
            // measurements go nowhere. Cheaper than gating every metric call.
            SdkMeterProvider::builder()
                .with_resource(resource.clone())
                .build()
        };
        let logger_provider = if self.logs_enabled {
            Some(build_logger_provider(&self.endpoint, resource)?)
        } else {
            None
        };

        global::set_tracer_provider(tracer_provider.clone());
        global::set_meter_provider(meter_provider.clone());

        if self.install_subscriber {
            install_subscriber(
                &self.service_name,
                &self.endpoint,
                &tracer_provider,
                &meter_provider,
                logger_provider.as_ref(),
                self.env_filter.as_deref(),
            )?;
        }

        let tracer = tracer_provider.tracer(self.service_name.clone());
        let capture_sql = self.capture_sql.unwrap_or_else(capture_sql_from_env);

        let shutdown =
            ShutdownHandle::new(tracer_provider, meter_provider.clone(), logger_provider);
        Ok(Otel::new(
            self.service_name,
            tracer,
            &meter_provider,
            shutdown,
            capture_sql,
        ))
    }
}

/// Parse [`CAPTURE_SQL_ENV`] as a boolean, accepting `1`, `true`, `on`, or
/// `yes` case-insensitively. Unset or unrecognized values are `false`.
fn capture_sql_from_env() -> bool {
    env::var(CAPTURE_SQL_ENV)
        .is_ok_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

fn build_resource(
    service_name: &str,
    service_version: Option<&str>,
    extras: &[KeyValue],
) -> Resource {
    let mut builder = Resource::builder().with_service_name(service_name.to_owned());
    if let Some(version) = service_version {
        builder = builder.with_attribute(KeyValue::new(
            opentelemetry_semantic_conventions::resource::SERVICE_VERSION,
            version.to_owned(),
        ));
    }
    if !extras.is_empty() {
        builder = builder.with_attributes(extras.iter().cloned());
    }
    builder.build()
}

fn build_tracer_provider(
    endpoint: &str,
    sampling_ratio: f64,
    resource: Resource,
) -> Result<SdkTracerProvider, Error> {
    let exporter = SpanExporter::builder()
        .with_tonic()
        .with_endpoint(endpoint)
        .build()
        .map_err(|e| Error::TraceExporter(e.to_string()))?;

    let sampler = if sampling_ratio >= 1.0 {
        Sampler::AlwaysOn
    } else if sampling_ratio <= 0.0 {
        Sampler::AlwaysOff
    } else {
        Sampler::TraceIdRatioBased(sampling_ratio)
    };

    Ok(SdkTracerProvider::builder()
        .with_batch_exporter(exporter)
        .with_sampler(Sampler::ParentBased(Box::new(sampler)))
        .with_resource(resource)
        .build())
}

fn build_meter_provider(
    endpoint: &str,
    interval: Duration,
    resource: Resource,
) -> Result<SdkMeterProvider, Error> {
    let exporter = MetricExporter::builder()
        .with_tonic()
        .with_endpoint(endpoint)
        .build()
        .map_err(|e| Error::MetricsExporter(e.to_string()))?;

    let reader = PeriodicReader::builder(exporter)
        .with_interval(interval)
        .build();

    Ok(SdkMeterProvider::builder()
        .with_reader(reader)
        .with_resource(resource)
        .build())
}

fn build_logger_provider(endpoint: &str, resource: Resource) -> Result<SdkLoggerProvider, Error> {
    let exporter = LogExporter::builder()
        .with_tonic()
        .with_endpoint(endpoint)
        .build()
        .map_err(|e| Error::LogsExporter(e.to_string()))?;

    Ok(SdkLoggerProvider::builder()
        .with_batch_exporter(exporter)
        .with_resource(resource)
        .build())
}

/// Assemble and install the process-wide subscriber.
///
/// # Why the OTLP layers carry their own filters
///
/// `crate::internal::export_allows` keeps the telemetry pipeline's own
/// dependencies (`h2`, `hyper`, `tonic`, and the SDK itself) out of the trace
/// and log bridges. Without it, exporting a batch produced HTTP/2 events that
/// became the next batch — see the module docs on [`crate::internal`] for the
/// 368 MB this cost before it was cut.
///
/// The filter goes on *both* OTLP layers, not just the log bridge: `h2`
/// instruments its connection handling with `tracing` spans, so the trace
/// pipeline would feed the loop on its own even with logs bridged safely.
/// `MetricsLayer` is left unfiltered — it only reacts to specially-named
/// fields, which none of these crates emit.
fn install_subscriber(
    service_name: &str,
    endpoint: &str,
    tracer_provider: &SdkTracerProvider,
    meter_provider: &SdkMeterProvider,
    logger_provider: Option<&SdkLoggerProvider>,
    filter_override: Option<&str>,
) -> Result<(), Error> {
    let filter = match filter_override {
        Some(f) => EnvFilter::try_new(f).map_err(|e| Error::Subscriber(e.to_string()))?,
        None => EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
    };

    let tracer = tracer_provider.tracer(service_name.to_owned());
    let otel_trace_layer =
        OpenTelemetryLayer::new(tracer).with_filter(filter_fn(internal::export_allows));
    let otel_metrics_layer = MetricsLayer::new(meter_provider.clone());
    let otel_log_bridge = logger_provider
        .map(opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new)
        .map(|bridge| bridge.with_filter(filter_fn(internal::export_allows)));

    tracing_subscriber::registry()
        .with(filter)
        // `.with_writer(stderr)` is load-bearing, not cosmetic: `fmt::layer()`
        // defaults to stdout, and `charter mcp` uses stdout as its JSON-RPC
        // channel — the first log line would corrupt the protocol stream. The
        // CLI's own `logging::install` writes to stderr for the same reason,
        // and these two are alternative installers of the *same* process-wide
        // subscriber, so they have to agree on the stream.
        //
        // `internal::fmt_allows` withholds the SDK's own failure diagnostics,
        // which the reporter layer below re-emits throttled instead.
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter_fn(internal::fmt_allows)),
        )
        .with(otel_trace_layer)
        .with(otel_metrics_layer)
        .with(otel_log_bridge)
        .with(ExportFailureReporter::new(endpoint))
        .try_init()
        .map_err(|e| Error::Subscriber(e.to_string()))?;

    Ok(())
}
