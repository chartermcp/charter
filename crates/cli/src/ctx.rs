//! Invocation-wide context, threaded to every subcommand.

use std::sync::Arc;

/// Settings that apply to the whole invocation rather than to one subcommand.
///
/// Built once in [`crate::run`] from the global flags and the process
/// telemetry handle, and handed to each subcommand's `run` by reference.
/// Subcommands read it; nothing mutates it.
#[derive(Debug, Clone)]
pub(crate) struct Ctx {
    // Seeded `crate::telemetry::install`'s filter derivation; kept for any
    // subcommand that later wants to vary behavior by verbosity, though
    // nothing currently reads it back.
    #[expect(dead_code)]
    pub verbosity: u8,
    /// Whether `--json` was passed. Read by every subcommand that can emit a
    /// machine-readable result.
    pub json: bool,
    // Not `pub`: `telemetry()` is the one place that does the `Arc::clone`,
    // centralizing what would otherwise be a `clippy::clone_on_ref_ptr` at
    // every call site.
    telemetry: otel::Handle,
}

impl Ctx {
    pub(crate) const fn new(verbosity: u8, json: bool, telemetry: otel::Handle) -> Self {
        Self {
            verbosity,
            json,
            telemetry,
        }
    }

    /// A cheap clone of the process telemetry handle ([`otel::Handle`] is an
    /// `Arc`), for anything downstream that needs to emit spans or metrics.
    pub(crate) fn telemetry(&self) -> otel::Handle {
        Arc::clone(&self.telemetry)
    }
}
