use opentelemetry_sdk::error::OTelSdkError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid OTLP endpoint `{endpoint}`: {reason}")]
    InvalidEndpoint { endpoint: String, reason: String },

    #[error("invalid sampling ratio {0}: must be in 0.0..=1.0")]
    InvalidSamplingRatio(f64),

    #[error("trace exporter init: {0}")]
    TraceExporter(String),

    #[error("otel sdk: {0}")]
    Sdk(#[from] OTelSdkError),

    #[error("metrics exporter init: {0}")]
    MetricsExporter(String),

    #[error("logs exporter init: {0}")]
    LogsExporter(String),

    #[error("tracing subscriber init: {0}")]
    Subscriber(String),
}
