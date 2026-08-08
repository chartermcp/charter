//! Installs the process-wide `tracing` subscriber, once, so the
//! `tracing::error!`/`warn!`/`info!`/`debug!` calls scattered across the
//! server, api, and queue crates actually go somewhere.
//!
//! Named `logging`, not `tracing`, to avoid shadowing the `tracing` crate
//! for every unqualified path in this file and anywhere it is imported.
//! [`crate::telemetry::install`] calls [`install`] once, before dispatch, so
//! no subcommand can log a line before a sink exists.
use tracing_subscriber::EnvFilter;

/// Derive the `RUST_LOG`-style filter this process should use from
/// `verbosity`.
///
/// Single source of truth for filter levels: both the plain `fmt` subscriber
/// [`install`] wires up and the OTLP-bridged one in
/// [`crate::telemetry::install`] call this, so they can't disagree about
/// what a given `-v` count or `RUST_LOG` value means.
///
/// # Precedence
///
/// `RUST_LOG`, when parseable, wins outright over the derived default.
/// Resolved here rather than left to the caller, since
/// `OtelBuilder::env_filter` would otherwise override `RUST_LOG`
/// unconditionally and break that contract for the OTLP path.
///
/// Otherwise the default level comes from `verbosity`: `0` is `info`, `1` is
/// `debug`, anything higher is `trace`. `info`, not `warn`, is the floor —
/// `charter serve`'s bind-address line must be visible with no flags, since
/// diagnosing a port conflict depends on seeing it. Do not add a
/// `CHARTER_LOG` variable: one override (`RUST_LOG`) is enough.
pub(crate) fn filter(verbosity: u8) -> String {
    let default_level = match verbosity {
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    // sqlx reports every Postgres NOTICE at `info`, and `ensure_schema`'s
    // idempotent DDL raises one per object, burying `charter migrate`'s own
    // confirmation under ~50 lines of "already exists, skipping" — so the
    // quiet (verbosity 0) default drops them to `warn`.
    //
    // `-v`/`-vv` still mean trace for charter's own crates and sqlx, but
    // `h2`/`hyper`/`hyper_util`/`tonic`/`tower` emit a trace event per
    // HTTP/2 frame — measured at 1,075,925 lines / 368 MB of noise on
    // `charter migrate -vv` in 30s once the OTLP exporter's gRPC connection
    // is included. Flooring these at `info` keeps connection-level
    // warnings/errors visible while dropping the per-frame spam;
    // `RUST_LOG` is still one env var away for anyone who needs it.
    //
    // OpenTelemetry crates get the same floor: their `debug` diagnostics are
    // a ~2-line/second heartbeat that dwarfs anything `-v` was meant to
    // surface on a long-lived `charter serve`. `warn`/`error` stay visible.
    let default = if verbosity == 0 {
        format!("{default_level},sqlx::postgres::notice=warn")
    } else {
        format!(
            "{default_level},h2=info,hyper=info,hyper_util=info,tonic=info,tower=info,\
             opentelemetry=info,opentelemetry_sdk=info"
        )
    };

    match std::env::var("RUST_LOG") {
        // Validate, don't just check presence: fall back rather than hand a
        // broken string to either subscriber path.
        Ok(value) if EnvFilter::try_new(&value).is_ok() => value,
        _ => default,
    }
}

/// Install the process's `tracing` subscriber, deriving its default level
/// from `verbosity` unless `RUST_LOG` overrides it (see [`filter`]).
///
/// Writes to stderr, not `tracing_subscriber::fmt()`'s default stdout:
/// `charter mcp` uses stdout as its JSON-RPC channel, so this must not
/// corrupt it. A second install (e.g. from `crates/server/tests/*.rs`) is
/// expected and harmless — the result is discarded via `try_init()` rather
/// than unwrapped.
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

    /// Serializes tests that mutate `RUST_LOG` — `set_var`/`remove_var` are
    /// process-global and `cargo test` runs in parallel threads, so without
    /// this one test's value leaks into another's assertions.
    static RUST_LOG_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Take [`RUST_LOG_GUARD`], ignoring poisoning so a panic in one test
    /// doesn't bury the others' failures too.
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

        // SAFETY: `_guard` excludes every other test that touches `RUST_LOG`.
        #[allow(unsafe_code)]
        unsafe {
            std::env::remove_var("RUST_LOG");
        }

        // Asserted as a set, not one exact string, so a new dependency that
        // narrates per-operation doesn't read as a regression.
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
        // A malformed default would panic downstream in `install`, which
        // hands the result straight to `EnvFilter::new`.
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

        // SAFETY: `_guard` excludes every other test that touches `RUST_LOG`.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("RUST_LOG", "warn");
        }
        // `RUST_LOG` wins outright at every verbosity level, overriding both
        // the notice-quieting and the h2/hyper/tonic/tower flooring.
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
