//! Builds the process-wide [`otel::Handle`] and installs exactly one
//! `tracing` subscriber for it — the composition root's answer to the fact
//! that [`crate::logging::install`] and `otel::OtelBuilder::install_tracing_subscriber`
//! each call `tracing_subscriber`'s global `try_init()`, and only one call to
//! that can ever win.
//!
//! The decision is env-gated, `Noop` by default: telemetry is opt-in, not a
//! second thing every deployment has to reason about. Set
//! `OTEL_EXPORTER_OTLP_ENDPOINT` to turn it on; leave it unset and nothing
//! about `charter`'s behavior changes from before this module existed.
//!
//! # Why this module owns a runtime
//!
//! The OTLP exporters are `tonic`/`hyper` clients: constructing one, and
//! every background flush the batch processors perform afterwards, requires
//! a Tokio reactor. But [`install`] deliberately runs *before* the dispatch
//! `match`, and each subcommand builds its own runtime inside its `run` —
//! `migrate`/`import`/`mcp` a current-thread one, `serve`/`work` a
//! multi-thread one. So at install time there is no runtime at all, and
//! building the exporter there panics outright with "there is no reactor
//! running" — which turned *every* command into an immediate crash the
//! moment the endpoint variable was set.
//!
//! Hence [`export_runtime`]: one small, process-lifetime runtime that exists
//! only to construct and drive the exporters. It is entered for the build
//! and again for the final flush, and otherwise stays out of the way — the
//! subcommand's own runtime still runs the actual work.

use std::sync::OnceLock;

/// The runtime the OTLP exporters are built on and flushed from.
///
/// One worker thread is plenty: nothing runs here except the batch
/// span/metric/log processors, which wake on an interval and write to a
/// socket. It is intentionally never dropped — the batch processors hold
/// handles to it for as long as the process is exporting, and tearing it
/// down early would strand the spans still queued for the final flush.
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
/// hard 3-second bound on the total wait.
///
/// Entering the runtime is required, not cosmetic: shutdown drains the batch
/// processors, which issue a final export — the same reactor requirement the
/// build has. Called once from [`crate::run`] after dispatch returns.
///
/// # Why the bound lives here, not inside `otel`
///
/// `otel::Handle::shutdown` fans out to three providers (traces, metrics,
/// logs), and it would be natural to hand each a timeout and let them
/// enforce it individually. That does not work: in `opentelemetry_sdk`
/// 0.32.1, `SdkMeterProvider::shutdown_with_timeout` takes the timeout as a
/// parameter named `_timeout` (`src/metrics/meter_provider.rs:113`) and
/// never reads it, so a per-provider timeout cannot bound the metrics leg at
/// all — a black-holed collector stalls it for however long the underlying
/// export call takes to give up, measured up to ~5s per provider, ~15s
/// worst case across all three. The only way to actually cap the total is to
/// run the whole flush somewhere this function can stop waiting on
/// regardless of what the SDK does internally: a detached thread plus
/// `recv_timeout` on the calling thread. If the flush finishes first, the
/// `send` wakes `recv_timeout` immediately; if it doesn't, this function
/// gives up at 3s and returns, leaving the spawned thread to finish or hang
/// on its own — the process is exiting either way, so nothing reaps it
/// explicitly.
///
/// This also sidesteps `PeriodicReader`'s current-thread-runtime deadlock
/// warning (`opentelemetry_sdk` `src/metrics/periodic_reader.rs:110`): the
/// shutdown work now always runs on a plain OS thread that enters the
/// (multi-thread) export runtime, never on whatever runtime the calling
/// subcommand happens to be using — which matters because `migrate`,
/// `import`, and `mcp` all build `new_current_thread` runtimes.
pub(crate) fn shutdown(handle: &otel::Handle) {
    let handle = std::sync::Arc::clone(handle);
    let (tx, rx) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        match export_runtime() {
            Some(runtime) => {
                let _guard = runtime.enter();
                handle.shutdown();
            }
            // No runtime means telemetry never started, so the handle is a
            // no-op and shutdown has nothing to flush.
            None => handle.shutdown(),
        }
        // The calling thread may already have timed out and moved on, in
        // which case nothing is listening and `send` returns an `Err` that
        // is deliberately ignored — the flush still ran to completion, which
        // is all this thread is responsible for.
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
/// builder installs the subscriber (stdout `fmt` plus the OTLP trace/metric/
/// log bridges) and the returned handle exports to that collector. Unset —
/// the common case — [`crate::logging::install`] installs the plain
/// subscriber exactly as it did before this module existed, and the handle
/// is [`otel::noop`], so every instrumented call site downstream (HTTP
/// middleware, db spans, the queue worker, ...) is inert: same behavior,
/// same log lines, zero OTLP traffic.
///
/// Call this once, from [`crate::run`], at the same point
/// [`crate::logging::install`] used to run: after the global flags are
/// parsed but before the dispatch `match`, so no subcommand — `mcp` included
/// — can log or emit a span before a sink exists.
///
/// Telemetry never fails startup: an OTLP setup error falls back to plain
/// logging and a `tracing::warn!`, rather than propagating and aborting the
/// process over a collector being unreachable at construction time.
pub(crate) fn install(verbosity: u8) -> otel::Handle {
    // An empty value is treated the same as unset rather than handed to the
    // builder, which would reject it with `Error::InvalidEndpoint` — a `.env`
    // file's `OTEL_EXPORTER_OTLP_ENDPOINT=` (present, empty) is a common way
    // to "unset" a variable without deleting the line, and should behave
    // like the line was never there instead of falling through to the noisy
    // warn-and-fall-back path below.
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

    // `crate::logging::filter` is the single source of truth for what a
    // given verbosity/`RUST_LOG` combination means, and it already resolves
    // the `RUST_LOG`-wins-outright precedence itself — see its doc comment.
    // Passing its *result* to `env_filter` (rather than, say, a raw
    // verbosity string) is what keeps that precedence intact here:
    // `OtelBuilder::env_filter` overrides `RUST_LOG` unconditionally once
    // set, so the override has to already be the fully-resolved value.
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
