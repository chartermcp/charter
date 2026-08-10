//! Installs the process's `tracing` subscriber, so log calls across the other
//! crates actually go somewhere. Called once, before any subcommand runs.
//!
//! Named `logging` rather than `tracing` so it doesn't shadow the crate.
use tracing_subscriber::EnvFilter;

/// Work out the log filter from `verbosity` and the raw `RUST_LOG` value.
/// Both subscriber paths call this, so they can't disagree about what `-v`
/// means. Takes `rust_log` explicitly rather than reading the environment
/// itself, so tests can drive it without mutating process globals.
///
/// A usable `RUST_LOG` wins outright. Otherwise `0` is `info`, `1` is `debug`,
/// and anything more is `trace`. The floor is `info` rather than `warn` because
/// the bind-address line has to be visible with no flags to diagnose a port
/// conflict.
pub(crate) fn filter(verbosity: u8, rust_log: Option<&str>) -> String {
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

    match rust_log {
        // Check it parses, rather than passing on something broken.
        Some(value) if EnvFilter::try_new(value).is_ok() => value.to_owned(),
        _ => default,
    }
}

/// Install the subscriber, at the level [`filter`] works out.
///
/// Writes to stderr, since `charter mcp` uses stdout for JSON-RPC. Installing
/// twice is harmless; the second call does nothing.
pub(crate) fn install(verbosity: u8) {
    let rust_log = std::env::var("RUST_LOG").ok();
    drop(
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(EnvFilter::new(filter(verbosity, rust_log.as_deref())))
            .try_init(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installing_twice_does_not_panic() {
        install(0);
        install(2);
    }

    #[test]
    fn filter_falls_back_to_verbosity_when_rust_log_is_unset_or_unparseable() {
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

        let quiet = filter(0, None);
        assert_eq!(quiet, "info,sqlx::postgres::notice=warn");
        for directive in floored {
            assert!(
                !quiet.contains(directive),
                "verbosity 0 asks for nothing extra, so it should not floor {directive}: {quiet}"
            );
        }

        for (verbosity, level) in [(1, "debug"), (2, "trace"), (3, "trace")] {
            let value = filter(verbosity, None);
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
            let value = filter(verbosity, None);
            assert!(
                EnvFilter::try_new(&value).is_ok(),
                "filter({verbosity}) produced an unparseable directive list: {value}"
            );
        }
    }

    #[test]
    fn filter_lets_a_parseable_rust_log_win_outright() {
        // Wins at every level, over both kinds of quietening above.
        for verbosity in 0..=3u8 {
            assert_eq!(filter(verbosity, Some("warn")), "warn");
        }
    }
}
