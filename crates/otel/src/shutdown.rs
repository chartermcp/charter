//! Graceful shutdown handle.
//!
//! Calling [`crate::Otel::shutdown`] flushes pending spans, metrics, and
//! logs to the exporter and tears down provider background tasks. Always
//! call it before exiting the process — without it the last few batches
//! may be dropped.

use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;

pub(crate) struct ShutdownHandle {
    tracer: SdkTracerProvider,
    meter: SdkMeterProvider,
    logger: Option<SdkLoggerProvider>,
}

impl ShutdownHandle {
    pub(crate) const fn new(
        tracer: SdkTracerProvider,
        meter: SdkMeterProvider,
        logger: Option<SdkLoggerProvider>,
    ) -> Self {
        Self {
            tracer,
            meter,
            logger,
        }
    }

    /// Flush all providers. Errors are logged but never propagated; shutdown
    /// is best-effort by design.
    pub(crate) fn shutdown(&self) {
        if let Err(err) = self.tracer.shutdown() {
            tracing::warn!(error = %err, "otel tracer shutdown failed");
        }
        if let Err(err) = self.meter.shutdown() {
            tracing::warn!(error = %err, "otel meter shutdown failed");
        }
        if let Some(logger) = &self.logger
            && let Err(err) = logger.shutdown()
        {
            tracing::warn!(error = %err, "otel logger shutdown failed");
        }
    }
}
