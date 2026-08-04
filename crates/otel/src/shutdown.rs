//! Graceful shutdown handle.
//!
//! Calling [`crate::Otel::shutdown`] flushes pending spans, metrics, and
//! logs to the exporter and tears down provider background tasks. Always
//! call it before exiting the process — without it the last few batches
//! may be dropped.

use std::time::Duration;

use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;

/// Per-provider flush budget.
///
/// Each provider's bare `shutdown()` defaults to 5s, so three unreachable
/// providers cost ~15s of process-exit latency — measured at +5s on a single
/// black-holed endpoint. One second each keeps the common case (a collector
/// that is simply gone) cheap without truncating a flush to a collector that
/// is merely slow.
///
/// This is a courtesy, not a guarantee: `SdkMeterProvider::shutdown_with_timeout`
/// ignores the duration it is handed. The enforceable bound lives in the
/// caller — see `cli::telemetry::shutdown`.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(1);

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

    /// Flush all providers, giving each at most [`FLUSH_TIMEOUT`]. Errors are
    /// logged but never propagated; shutdown is best-effort by design.
    pub(crate) fn shutdown(&self) {
        if let Err(err) = self.tracer.shutdown_with_timeout(FLUSH_TIMEOUT) {
            tracing::warn!(error = %err, "otel tracer shutdown failed");
        }
        if let Err(err) = self.meter.shutdown_with_timeout(FLUSH_TIMEOUT) {
            tracing::warn!(error = %err, "otel meter shutdown failed");
        }
        if let Some(logger) = &self.logger
            && let Err(err) = logger.shutdown_with_timeout(FLUSH_TIMEOUT)
        {
            tracing::warn!(error = %err, "otel logger shutdown failed");
        }
    }
}
