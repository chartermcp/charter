//! Installs the process-wide `tracing` subscriber, once, so the roughly 150
//! `tracing::error!`/`warn!`/`info!`/`debug!` calls scattered across the
//! server, api, and queue crates actually go somewhere.
//!
//! Named `logging`, not `tracing` — a module `crate::logging` living where a
//! module `crate::tracing` would otherwise sit avoids shadowing the
//! `tracing` crate for every unqualified path in this file and anywhere it
//! is imported.
//!
//! Nothing installs a subscriber anywhere else in the binary before
//! [`crate::telemetry::install`] runs: every one of those ~150 events was
//! being formatted and immediately dropped, in every command including
//! `charter serve`. [`crate::telemetry::install`] is called once from
//! [`crate::run`], derives `verbosity` from the same `-v`/`CHARTER_VERBOSE`
//! value every subcommand reads, and runs before the dispatch `match`, so no
//! subcommand, `mcp` included, can log a line before a sink exists — this
//! module's [`install`] is one of the two sinks it may end up installing.
use tracing_subscriber::EnvFilter;

/// Derive the `RUST_LOG`-style filter this process should use from
/// `verbosity`.
///
/// This is the single source of truth for filter levels: both subscriber
/// paths — the plain `fmt` one [`install`] wires up, and the OTLP-bridged one
/// [`crate::telemetry::install`] hands to `otel::OtelBuilder::env_filter`
/// when a collector is configured — call this function, so the two can never
/// disagree about what level a given `-v` count or `RUST_LOG` value means.
///
/// # Precedence
///
/// `RUST_LOG`, when set to a value [`EnvFilter`] can parse, wins outright —
/// the ecosystem-standard variable, and the same one `crates/otel`'s builder
/// already honors via `try_from_default_env`. This function resolves that
/// precedence itself and returns the final string either way, rather than
/// leaving it to the caller: `OtelBuilder::env_filter` overrides `RUST_LOG`
/// unconditionally once set, so a caller that unconditionally forwarded a
/// verbosity-only string to it would silently break the "`RUST_LOG` wins"
/// contract the plain path has always had. Resolving here means both paths
/// stay consistent by construction instead of by convention.
///
/// Otherwise the default level comes from `verbosity`: `0` is `info`, `1` is
/// `debug`, anything higher is `trace`. `info`, not `warn`, is the floor on
/// purpose — `charter serve`'s bind-address line is a `tracing::info!`, and
/// it must be visible with no flags at all, since diagnosing a port conflict
/// depends on seeing it; `info` also happens to be the level that carries
/// every currently-dropped `error!` call. Do not add a `CHARTER_LOG`
/// variable: one override (`RUST_LOG`) is enough, and a second would only
/// raise the question of which wins.
pub(crate) fn filter(verbosity: u8) -> String {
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
    //
    // `-vv` (and `-v`) should still mean trace for charter's own crates and
    // for sqlx — but `h2`, `hyper`, `hyper_util`, `tonic`, and `tower` emit a
    // trace event per HTTP/2 frame, and once telemetry is on, the OTLP
    // exporter's own gRPC connection to the collector keeps that traffic
    // flowing for the life of the process. Measured on `charter migrate`:
    // 1,075,925 lines / 368 MB of h2/tonic frame noise to stderr in 30s at
    // `-vv`, burying every line the operator actually asked for. Flooring
    // these five crates at `info` leaves connection-level warnings/errors
    // visible while dropping the per-frame spam; a caller who genuinely needs
    // that detail still has `RUST_LOG` one env var away.
    //
    // The OpenTelemetry crates get the same treatment for the same reason.
    // Their `debug` diagnostics are a heartbeat, not events: measured at 2
    // lines a second forever ("BatchLogProcessor.ExportingDueToTimer" once per
    // scheduled flush, per processor), which on a long-lived `charter serve`
    // dwarfs anything the operator turned `-v` on to see. `warn` and `error`
    // stay visible — and those are the ones that matter, since
    // `otel::internal::ExportFailureReporter` turns them into a single
    // throttled line about the collector being unreachable.
    let default = if verbosity == 0 {
        format!("{default_level},sqlx::postgres::notice=warn")
    } else {
        format!(
            "{default_level},h2=info,hyper=info,hyper_util=info,tonic=info,tower=info,\
             opentelemetry=info,opentelemetry_sdk=info"
        )
    };

    match std::env::var("RUST_LOG") {
        // Validate, don't just check presence: a `RUST_LOG` with directive
        // syntax `EnvFilter` rejects is exactly what
        // `EnvFilter::try_from_default_env().unwrap_or_else(...)` used to
        // fall back on, and this function has to reproduce that fallback
        // rather than hand a broken string to either subscriber path.
        Ok(value) if EnvFilter::try_new(&value).is_ok() => value,
        _ => default,
    }
}

/// Install the process's `tracing` subscriber, deriving its default level
/// from `verbosity` unless `RUST_LOG` overrides it (see [`filter`]).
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
/// # A second install is expected
///
/// `crates/server/tests/*.rs` install their own subscriber under `cargo
/// test`; whichever call wins still leaves the process with exactly one
/// sink, so the result here is discarded via `try_init()` rather than
/// `.unwrap()`/`.expect()` — the same `let _ = ...` convention those test
/// call sites already use, and required here since `unwrap_used`/
/// `expect_used` are workspace-denied/warned outside tests.
pub(crate) fn install(verbosity: u8) {
    drop(
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(EnvFilter::new(filter(verbosity)))
            .try_init(),
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    /// Serializes the tests that mutate `RUST_LOG`.
    ///
    /// `set_var`/`remove_var` are process-global, and `cargo test` runs these
    /// in parallel threads — so without this the "`RUST_LOG` wins" test's
    /// `warn` was visible to the fallback test mid-assertion, which read as
    /// `filter(2)` returning `warn` instead of `trace`. Any test that touches
    /// the variable must hold this guard for as long as it depends on the
    /// value being what it set.
    static RUST_LOG_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Take [`RUST_LOG_GUARD`], ignoring poisoning: a panic in one of these
    /// tests is already being reported, and refusing the lock afterwards
    /// would bury it under unrelated failures.
    fn lock_rust_log() -> std::sync::MutexGuard<'static, ()> {
        RUST_LOG_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn installing_twice_does_not_panic() {
        install(0);
        install(2);
    }

    #[test]
    fn filter_falls_back_to_verbosity_when_rust_log_is_unset_or_unparseable() {
        let _guard = lock_rust_log();

        // SAFETY: `_guard` excludes every other test that touches `RUST_LOG`,
        // and it is held for the whole body — so nothing can set the variable
        // between this call and the assertions that depend on it being unset.
        #[allow(unsafe_code)]
        unsafe {
            std::env::remove_var("RUST_LOG");
        }

        // Every crate `-v` and above floors at `info`. Asserted as a set
        // rather than as one exact string: the list grows whenever a
        // dependency turns out to narrate per-operation, and a whole-string
        // assertion makes every such addition look like a regression.
        let floored = [
            "h2=info",
            "hyper=info",
            "hyper_util=info",
            "tonic=info",
            "tower=info",
            "opentelemetry=info",
            "opentelemetry_sdk=info",
        ];

        let quiet = filter(0);
        assert_eq!(quiet, "info,sqlx::postgres::notice=warn");
        for directive in floored {
            assert!(
                !quiet.contains(directive),
                "verbosity 0 asks for nothing extra, so it should not floor {directive}: {quiet}"
            );
        }

        for (verbosity, level) in [(1, "debug"), (2, "trace"), (3, "trace")] {
            let value = filter(verbosity);
            assert!(
                value.starts_with(level),
                "filter({verbosity}) should default to {level}: {value}"
            );
            for directive in floored {
                assert!(
                    value.contains(directive),
                    "filter({verbosity}) should floor {directive}: {value}"
                );
            }
            assert!(
                !value.contains("sqlx::postgres::notice=warn"),
                "verbosity >= 1 should not quiet sqlx notices: {value}"
            );
        }
    }

    #[test]
    fn filter_output_always_parses_as_an_env_filter() {
        // Every directive list this function can produce, at every verbosity
        // it distinguishes behavior for, must be valid `EnvFilter` syntax —
        // a malformed default would panic downstream in `install` (which
        // hands the result straight to `EnvFilter::new`) or silently disable
        // filtering in the OTLP-bridged path. Doesn't touch `RUST_LOG`
        // itself; whatever the process's current value is (or isn't) still
        // has to round-trip through `EnvFilter::try_new`.
        for verbosity in 0..=3u8 {
            let value = filter(verbosity);
            assert!(
                EnvFilter::try_new(&value).is_ok(),
                "filter({verbosity}) produced an unparseable directive list: {value}"
            );
        }
    }

    #[test]
    fn filter_lets_a_parseable_rust_log_win_outright() {
        let _guard = lock_rust_log();

        // SAFETY: `_guard` excludes every other test that touches `RUST_LOG`,
        // and it is held until after the variable is restored below.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("RUST_LOG", "warn");
        }
        // Even `verbosity = 0`'s notice-quieting, and every verbosity's
        // h2/hyper/tonic/tower flooring, is overridden: `RUST_LOG` wins
        // outright, not merely as a higher-precedence default, at every
        // verbosity level.
        for verbosity in 0..=3u8 {
            assert_eq!(filter(verbosity), "warn");
        }

        // SAFETY: restore process state so later tests see it unset again.
        #[allow(unsafe_code)]
        unsafe {
            std::env::remove_var("RUST_LOG");
        }
    }
}
