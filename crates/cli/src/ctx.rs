//! Invocation-wide context, threaded to every subcommand.

/// Settings that apply to the whole invocation rather than to one subcommand.
///
/// Built once in [`crate::run`] from the global flags and handed to each
/// subcommand's `run` by reference. Subcommands read it; nothing mutates it.
#[derive(Debug, Clone)]
pub(crate) struct Ctx {
    // Read by `crate::logging::install` to derive the default filter level
    // before any subcommand runs; every subcommand itself still takes `_ctx`.
    pub verbosity: u8,
}

impl Ctx {
    pub(crate) const fn new(verbosity: u8) -> Self {
        Self { verbosity }
    }
}
