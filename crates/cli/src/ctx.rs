//! Invocation-wide context, threaded to every subcommand.

use std::sync::Arc;

/// Settings that apply to the whole invocation rather than to one subcommand.
///
/// Built once in [`crate::run`] from the global flags and the process
/// telemetry handle, and handed to each subcommand's `run` by reference.
/// Subcommands read it; nothing mutates it.
#[derive(Debug, Clone)]
pub(crate) struct Ctx {
    // The value that seeded `crate::telemetry::install`'s filter derivation,
    // carried here for any subcommand that later wants to vary its own
    // behavior by verbosity. The install itself reads `cli.global.verbose`
    // directly in `crate::run`, before this `Ctx` can exist — its handle is
    // one of this struct's own fields — so nothing currently reads the field
    // back off a built `Ctx`, unlike every other field here.
    #[allow(dead_code)]
    pub verbosity: u8,
    // Not `pub`: every consumer needs an owned clone to hand to `server`/
    // `queue` constructors (`ServerOptions`, `server::jobs::worker`), so the
    // `telemetry()` accessor is the one place that does the `Arc::clone` —
    // `clippy::clone_on_ref_ptr` is workspace-denied on a bare `.clone()`
    // call against an `Arc`, so a direct field read here would just push
    // that same clone onto every call site instead of centralizing it.
    telemetry: otel::Handle,
}

impl Ctx {
    pub(crate) const fn new(verbosity: u8, telemetry: otel::Handle) -> Self {
        Self {
            verbosity,
            telemetry,
        }
    }

    /// A clone of the process telemetry handle — cheap, since [`otel::Handle`]
    /// is an `Arc` under the hood. Hand this to anything downstream that
    /// needs to emit spans or metrics (`ServerOptions`,
    /// `server::jobs::worker`, ...); [`crate::run`] retains the original to
    /// call [`otel::Telemetry::shutdown`] once, after every subcommand
    /// returns.
    pub(crate) fn telemetry(&self) -> otel::Handle {
        Arc::clone(&self.telemetry)
    }
}
