//! Builds the process-wide [`otel::Handle`] and installs the one `tracing`
//! subscriber the process gets. Off unless `OTEL_EXPORTER_OTLP_ENDPOINT` is set.
//!
//! It owns a small runtime because the exporters need one to be built and
//! flushed, and [`install`] runs before any subcommand has made its own.

use std::sync::OnceLock;

/// The runtime the exporters are built on and flushed from. One thread is
/// plenty, and it is never dropped — the exporters hold on to it.
fn export_runtime() -> Option<&'static tokio::runtime::Runtime> {
    static RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("charter-otel")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}

/// Flush and shut down the exporters, waiting at most 3 seconds.
///
/// The wait is capped here rather than by asking the SDK, because
/// `opentelemetry_sdk` 0.32.1 ignores the timeout passed to
/// `SdkMeterProvider::shutdown_with_timeout` — an unreachable collector can
/// otherwise stall for around 15 seconds. Running it on its own thread also
/// avoids a deadlock warning from the SDK's periodic reader.
pub(crate) fn shutdown(handle: &otel::Handle) {
    let handle = std::sync::Arc::clone(handle);
    let (tx, rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        match export_runtime() {
            Some(runtime) => {
                let _guard = runtime.enter();
                handle.shutdown();
            }
            // No runtime means telemetry never started.
            None => handle.shutdown(),
        }
        // The caller may have given up already; the flush still finished.
        let _ = tx.send(());
    });

    if rx.recv_timeout(std::time::Duration::from_secs(3)).is_err() {
        tracing::warn!(
            "telemetry flush did not complete within 3s; some spans/metrics may be lost"
        );
    }
}

/// Build the telemetry handle and install the `tracing` subscriber.
///
/// Without `OTEL_EXPORTER_OTLP_ENDPOINT` the handle does nothing and logging is
/// unchanged. Call once, before any subcommand runs, so nothing can log before
/// there is somewhere for it to go.
///
/// Never fails startup — a broken OTLP setup warns and falls back to plain
/// logging.
pub(crate) fn install(verbosity: u8) -> otel::Handle {
    // An empty value counts as unset: a bare `KEY=` line in `.env` is a common
    // way to switch something off, and the builder would reject it.
    let endpoint = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .ok()
        .filter(|endpoint| !endpoint.is_empty());

    let Some(endpoint) = endpoint else {
        crate::logging::install(verbosity);
        return otel::noop();
    };

    let Some(runtime) = export_runtime() else {
        crate::logging::install(verbosity);
        tracing::warn!("telemetry disabled: could not start the OTLP export runtime");
        return otel::noop();
    };
    // Building the exporter outside a runtime panics rather than erroring.
    let _guard = runtime.enter();

    // Pass the resolved filter, not the raw verbosity, or this would override
    // `RUST_LOG` instead of losing to it.
    let rust_log = std::env::var("RUST_LOG").ok();
    match otel::Otel::builder()
        .service_name("charter")
        .service_version(env!("CARGO_PKG_VERSION"))
        .otlp_endpoint(endpoint)
        .env_filter(crate::logging::filter(verbosity, rust_log.as_deref()))
        .install_tracing_subscriber()
        .build()
    {
        Ok(o) => std::sync::Arc::new(o),
        Err(err) => {
            crate::logging::install(verbosity);
            tracing::warn!(error = %err, "telemetry disabled: OTLP setup failed");
            otel::noop()
        }
    }
}
