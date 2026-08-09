//! Installs the process's `tracing` subscriber, so log calls across the other
//! crates actually go somewhere. Called once, before any subcommand runs.
//!
//! Named `logging` rather than `tracing` so it doesn't shadow the crate.
use tracing_subscriber::EnvFilter;

/// Work out the log filter from `verbosity`. Both subscriber paths call this,
/// so they can't disagree about what `-v` means.
///
/// A usable `RUST_LOG` wins outright. Otherwise `0` is `info`, `1` is `debug`,
/// and anything more is `trace`. The floor is `info` rather than `warn` because
/// the bind-address line has to be visible with no flags to diagnose a port
/// conflict.
pub(crate) fn filter(verbosity: u8) -> String {
    let default_level = match verbosity {
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    // Two sources of noise get quietened. Postgres notices, because the
    // idempotent DDL raises one per object and buries `charter migrate`'s own
    // output. And the HTTP/2 and telemetry crates, which log per frame — on
    // `charter migrate -vv` that measured over a million lines in 30 seconds.
    // Their warnings and errors still come through, and `RUST_LOG` overrides
    // all of it.
    let default = if verbosity == 0 {
        format!("{default_level},sqlx::postgres::notice=warn")
    } else {
        format!(
            "{default_level},h2=info,hyper=info,hyper_util=info,tonic=info,tower=info,\
             opentelemetry=info,opentelemetry_sdk=info"
        )
    };

    match std::env::var("RUST_LOG") {
        // Check it parses, rather than passing on something broken.
        Ok(value) if EnvFilter::try_new(&value).is_ok() => value,
        _ => default,
    }
}

/// Install the subscriber, at the level [`filter`] works out.
///
/// Writes to stderr, since `charter mcp` uses stdout for JSON-RPC. Installing
/// twice is harmless; the second call does nothing.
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

    /// `RUST_LOG` is process-wide and these tests run in parallel, so they
    /// have to take turns.
    static RUST_LOG_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Take the lock, ignoring poisoning so one panic doesn't fail the rest.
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

        // Checked individually, so adding another noisy dependency later
        // doesn't look like a regression.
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
        // `install` passes this straight to `EnvFilter::new`, which panics.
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
        // Wins at every level, over both kinds of quietening above.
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
