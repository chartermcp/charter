//! Installs the process-wide `tracing` subscriber, once, so the roughly 150
//! `tracing::error!`/`warn!`/`info!`/`debug!` calls scattered across the
//! server, api, and queue crates actually go somewhere.
//!
//! Named `logging`, not `tracing` — a module `crate::logging` living where a
//! module `crate::tracing` would otherwise sit avoids shadowing the
//! `tracing` crate for every unqualified path in this file and anywhere it
//! is imported.
//!
//! Nothing installs a subscriber anywhere else in the binary before this
//! runs: every one of those ~150 events was being formatted and immediately
//! dropped, in every command including `charter serve`. [`install`] is
//! called once from [`crate::run`], after `Ctx` is built — so the level it
//! derives depends on the same `-v`/`CHARTER_VERBOSE` value every subcommand
//! reads — and before the dispatch `match`, so no subcommand, `mcp`
//! included, can log a line before the sink exists.
use tracing_subscriber::EnvFilter;

/// Install the process's `tracing` subscriber, deriving its default level
/// from `verbosity` unless `RUST_LOG` overrides it.
///
/// # Stream
///
/// `.with_writer(std::io::stderr)` is load-bearing, not incidental:
/// `tracing_subscriber::fmt()` defaults to stdout, which would corrupt
/// `charter mcp`'s JSON-RPC channel the first time anything downstream logged
/// a line. Writing to stderr instead is what makes it safe to call this
/// unconditionally for every subcommand, `mcp` included — the same
/// stdout/stderr split `crate::output` applies to the CLI's own output.
///
/// # Precedence
///
/// `RUST_LOG`, when set, wins outright — the ecosystem-standard variable, and
/// the same one `crates/otel`'s builder already honors via
/// `try_from_default_env`. Otherwise the default level comes from
/// `verbosity`: `0` is `info`, `1` is `debug`, anything higher is `trace`.
/// `info`, not `warn`, is the floor on purpose — `charter serve`'s
/// bind-address line is a `tracing::info!`, and it must be visible with no
/// flags at all, since diagnosing a port conflict depends on seeing it;
/// `info` also happens to be the level that carries every currently-dropped
/// `error!` call. Do not add a `CHARTER_LOG` variable: one override
/// (`RUST_LOG`) is enough, and a second would only raise the question of
/// which wins.
///
/// # A second install is expected
///
/// `crates/server/tests/*.rs` install their own subscriber under `cargo
/// test`; whichever call wins still leaves the process with exactly one
/// sink, so the result here is discarded via `try_init()` rather than
/// `.unwrap()`/`.expect()` — the same `let _ = ...` convention those test
/// call sites already use, and required here since `unwrap_used`/
/// `expect_used` are workspace-denied/warned outside tests.
pub(crate) fn install(verbosity: u8) {
    let default_level = match verbosity {
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    // sqlx reports every Postgres NOTICE at `info`, and `ensure_schema`'s
    // idempotent `CREATE TABLE IF NOT EXISTS` DDL raises one per object — so
    // a bare `charter migrate` buried its own confirmation under ~50 lines of
    // "already exists, skipping". Those notices say nothing the operator
    // needs, so the quiet default drops them to `warn`, which still lets a
    // genuine problem through. Only the `verbosity == 0` default does this:
    // asking for detail with `-v` means asking for all of it.
    let default = if verbosity == 0 {
        format!("{default_level},sqlx::postgres::notice=warn")
    } else {
        default_level.to_owned()
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default));

    drop(
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(filter)
            .try_init(),
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    #[test]
    fn installing_twice_does_not_panic() {
        install(0);
        install(2);
    }
}
