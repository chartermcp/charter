//! Builds the process-wide [`otel::Handle`] and installs exactly one
//! `tracing` subscriber for it, since both [`crate::logging::install`] and
//! `otel::OtelBuilder::install_tracing_subscriber` call the same global
//! `try_init()`, and only one call can win.
//!
//! Env-gated, `Noop` by default: set `OTEL_EXPORTER_OTLP_ENDPOINT` to turn
//! telemetry on; leave it unset and behavior is unchanged.
//!
//! # Why this module owns a runtime
//!
//! The OTLP exporters are `tonic`/`hyper` clients that need a Tokio reactor
//! to build and to flush, but [`install`] runs *before* each subcommand
//! builds its own runtime — so building the exporter here would otherwise
//! panic with "there is no reactor running". [`export_runtime`] is a small,
//! process-lifetime runtime that exists only to construct and drive the
//! exporters, entered for the build and again for the final flush; the
//! subcommand's own runtime still runs the actual work.

use std::sync::OnceLock;

/// The runtime the OTLP exporters are built on and flushed from.
///
/// One worker thread is plenty — only the batch processors run here, waking
/// on an interval to write to a socket. Intentionally never dropped: the
/// processors hold handles to it for as long as the process is exporting.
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

/// Flush and tear down the exporters, from inside the export runtime, with a
/// hard 3-second bound on the total wait. Called once from [`crate::run`]
/// after dispatch returns.
///
/// # Why the bound lives here, not inside `otel`
///
/// A per-provider timeout can't bound this: in `opentelemetry_sdk` 0.32.1,
/// `SdkMeterProvider::shutdown_with_timeout` never reads its `_timeout`
/// parameter (`src/metrics/meter_provider.rs:113`), so a black-holed
/// collector can stall the metrics leg for up to ~15s worst case. Instead
/// the flush runs on a detached thread with `recv_timeout` on the calling
/// side, capping the wait regardless of what the SDK does internally; the
/// spawned thread finishes or hangs on its own after that.
///
/// Running on a plain OS thread (entering the multi-thread export runtime)
/// also sidesteps `PeriodicReader`'s current-thread-runtime deadlock warning
/// (`src/metrics/periodic_reader.rs:110`), which matters since `migrate`,
/// `import`, and `mcp` build `new_current_thread` runtimes.
pub(crate) fn shutdown(handle: &otel::Handle) {
    let handle = std::sync::Arc::clone(handle);
    let (tx, rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        match export_runtime() {
            Some(runtime) => {
                let _guard = runtime.enter();
                handle.shutdown();
            }
            // No runtime means telemetry never started, so this is a no-op.
            None => handle.shutdown(),
        }
        // Ignored: the calling thread may have already timed out and moved
        // on, but the flush still ran to completion regardless.
        let _ = tx.send(());
    });

    if rx.recv_timeout(std::time::Duration::from_secs(3)).is_err() {
        tracing::warn!(
            "telemetry flush did not complete within 3s; some spans/metrics may be lost"
        );
    }
}

/// Build the process telemetry handle and install exactly one `tracing`
/// subscriber.
///
/// With `OTEL_EXPORTER_OTLP_ENDPOINT` set to a non-empty value, the `otel`
/// builder installs the subscriber and the returned handle exports to that
/// collector. Unset (the common case), [`crate::logging::install`] installs
/// the plain subscriber and the handle is [`otel::noop`] — every
/// instrumented call site downstream is inert: same log lines, zero OTLP
/// traffic.
///
/// Call once, from [`crate::run`], before the dispatch `match`, so no
/// subcommand can log or emit a span before a sink exists.
///
/// Never fails startup: an OTLP setup error falls back to plain logging and
/// a `tracing::warn!` rather than aborting the process.
pub(crate) fn install(verbosity: u8) -> otel::Handle {
    // An empty value is treated as unset rather than handed to the builder
    // (which would reject it with `Error::InvalidEndpoint`) since a bare
    // `OTEL_EXPORTER_OTLP_ENDPOINT=` line in `.env` is a common way to
    // "unset" a variable without deleting it.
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
    // See the module docs: building a tonic exporter outside a reactor is a
    // panic, not an `Err`, so the guard has to wrap the `build()` call.
    let _guard = runtime.enter();

    // Passing `filter`'s already-resolved result, not a raw verbosity
    // string, keeps the `RUST_LOG`-wins precedence intact: `env_filter`
    // overrides `RUST_LOG` unconditionally once set.
    match otel::Otel::builder()
        .service_name("charter")
        .service_version(env!("CARGO_PKG_VERSION"))
        .otlp_endpoint(endpoint)
        .env_filter(crate::logging::filter(verbosity))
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
