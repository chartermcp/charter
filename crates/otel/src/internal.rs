//! Guards against telemetry-induced telemetry.
//!
//! The OTLP exporters are `tonic` gRPC clients, and `h2`/`hyper`/`tonic`
//! narrate their own HTTP/2 traffic with `tracing` spans/events. The SDK's
//! `enter_telemetry_suppressed_scope()` guard is thread-local and doesn't
//! cover the reactor thread doing the actual socket I/O, so without a cut
//! here every export becomes log records describing its own transmission,
//! batched and exported, generating more of the same. Measured on `charter
//! migrate -vv` against a refused collector: 1,075,925 stderr lines and 368
//! MB in 30 seconds, versus 1 line with telemetry off. [`is_telemetry_internal`]
//! is that cut — pipeline-dependency events never reach the OTLP or trace
//! bridges.
//!
//! Cutting the loop still leaves the SDK's own per-batch failure
//! diagnostics (96 raw lines in the same 30s run). [`ExportFailureReporter`]
//! collapses those into one line on first failure, then at most one line
//! per [`REPORT_INTERVAL`] with a suppressed-count.

use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

/// How long [`ExportFailureReporter`] stays quiet between reports.
///
/// A collector outage is usually minutes-to-hours; a line a minute is enough
/// to see it start, see it persist, and see it stop, without competing with
/// the application's own logs.
const REPORT_INTERVAL: Duration = Duration::from_secs(60);

/// The OpenTelemetry crates, whose diagnostics [`ExportFailureReporter`] owns.
///
/// `opentelemetry_sdk` is listed separately because `env!("CARGO_PKG_NAME")`
/// keeps its underscore, unlike the hyphenated `opentelemetry-otlp` /
/// `opentelemetry-appender-tracing` siblings covered by `opentelemetry`.
const OTEL_CRATES: [&str; 2] = ["opentelemetry", "opentelemetry_sdk"];

/// The transport stack the exporters run on, which narrates every HTTP/2
/// frame it sends — including the frames carrying the telemetry itself.
const TRANSPORT_CRATES: [&str; 5] = ["tonic", "hyper", "hyper_util", "h2", "tower"];

/// Whether `target` names `krate` or a module inside it.
///
/// Boundary-aware rather than a bare `starts_with` (`hyperfine` is not
/// `hyper`). Both `::` (module paths) and `-` (`CARGO_PKG_NAME` targets like
/// `opentelemetry-sdk`) count as boundaries.
fn is_crate(target: &str, krate: &str) -> bool {
    target
        .strip_prefix(krate)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::") || rest.starts_with('-'))
}

/// Whether `target` belongs to one of the OpenTelemetry crates.
fn is_otel(target: &str) -> bool {
    OTEL_CRATES.iter().any(|krate| is_crate(target, krate))
}

/// Whether this event or span belongs to the telemetry pipeline itself and
/// must not be fed back into it (see module docs).
pub(crate) fn is_telemetry_internal(target: &str) -> bool {
    is_otel(target) || TRANSPORT_CRATES.iter().any(|krate| is_crate(target, krate))
}

/// Whether this is an OpenTelemetry SDK failure diagnostic that
/// [`ExportFailureReporter`] reports in throttled form.
///
/// Narrower than [`is_telemetry_internal`]: only OpenTelemetry crates (`h2`/
/// `hyper` at `-vv` are ordinary logs the operator asked for) and only
/// `WARN`/`ERROR` (SDK `debug`/`info` stays verbatim).
fn is_sdk_failure(meta: &Metadata<'_>) -> bool {
    is_otel(meta.target()) && *meta.level() <= Level::WARN
}

/// `fmt` layer filter: suppresses events [`ExportFailureReporter`] re-emits
/// in throttled form.
pub(crate) fn fmt_allows(meta: &Metadata<'_>) -> bool {
    !is_sdk_failure(meta)
}

/// OTLP layer filter (trace bridge and log bridge).
pub(crate) fn export_allows(meta: &Metadata<'_>) -> bool {
    !is_telemetry_internal(meta.target())
}

/// The fields worth quoting out of an SDK failure diagnostic.
///
/// The SDK emits these as `otel_error!(name: "...", error = ...)` or
/// `otel_warn!(name: "...", message = ...)`, which reach `tracing` as a `name`
/// field plus one of `error`/`message`.
#[derive(Default)]
struct Failure {
    name: Option<String>,
    detail: Option<String>,
}

impl Visit for Failure {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "name" => self.name = Some(value.to_owned()),
            // `error` (export failures) or `message` (lifecycle warnings);
            // first one wins.
            "error" | "message" if self.detail.is_none() => {
                self.detail = Some(value.to_owned());
            }
            _ => {}
        }
    }
}

/// Render the operator-facing line for a failure. Split out from
/// [`ExportFailureReporter::on_event`] so it's unit testable without
/// installing a subscriber (which can only happen once per process).
fn message(endpoint: &str, failure: &Failure, suppressed: u64) -> String {
    let detail = match (failure.name.as_deref(), failure.detail.as_deref()) {
        (Some(name), Some(detail)) => format!("{name}: {detail}"),
        (Some(name), None) => name.to_owned(),
        (None, Some(detail)) => detail.to_owned(),
        (None, None) => "no detail reported".to_owned(),
    };

    let line = format!(
        "warning: telemetry export to {endpoint} is failing ({detail}); \
         charter is unaffected and will keep retrying"
    );
    if suppressed == 0 {
        return line;
    }
    let interval = REPORT_INTERVAL.as_secs();
    format!("{line} — {suppressed} further failures suppressed in the last {interval}s")
}

/// Collapses the OpenTelemetry SDK's failure diagnostics into at most one line per
/// [`REPORT_INTERVAL`].
pub(crate) struct ExportFailureReporter {
    endpoint: String,
    suppressed: AtomicU64,
    last_report: Mutex<Option<Instant>>,
}

impl ExportFailureReporter {
    /// Build a reporter for the collector at `endpoint`, named in every
    /// line it writes.
    pub(crate) fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            suppressed: AtomicU64::new(0),
            last_report: Mutex::new(None),
        }
    }

    /// Decide whether this failure gets a line, returning how many were
    /// suppressed since the last one. Takes `now` rather than reading the
    /// clock so the 60s throttle window is testable without sleeping.
    fn should_report(&self, now: Instant) -> Option<u64> {
        // Guard confined to this block so it's released before the atomics
        // are touched.
        let report = {
            let mut last = self
                .last_report
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            match *last {
                Some(prev) if now.duration_since(prev) < REPORT_INTERVAL => false,
                // First failure ever, or first after a quiet window.
                Some(_) | None => {
                    *last = Some(now);
                    true
                }
            }
        };

        if report {
            Some(self.suppressed.swap(0, Ordering::Relaxed))
        } else {
            self.suppressed.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

impl<S: Subscriber> Layer<S> for ExportFailureReporter {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        if !is_sdk_failure(event.metadata()) {
            return;
        }
        let Some(suppressed) = self.should_report(Instant::now()) else {
            return;
        };

        let mut failure = Failure::default();
        event.record(&mut failure);

        // Written straight to the handle, not through `tracing`: re-entering
        // the subscriber from `on_event` is the recursion this module
        // exists to prevent. Write failures are dropped as non-critical.
        let line = message(&self.endpoint, &failure, suppressed);
        drop(writeln!(std::io::stderr().lock(), "{line}"));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    #[test]
    fn telemetry_pipeline_crates_are_internal() {
        for target in [
            "opentelemetry",
            "opentelemetry_sdk",
            "opentelemetry-otlp",
            "opentelemetry-appender-tracing",
            "opentelemetry::global",
            "h2",
            "h2::proto::streams::prioritize",
            "h2::codec::framed_write",
            "hyper::client::conn",
            "hyper_util::client::legacy",
            "tonic::transport::channel",
            "tower::buffer::worker",
        ] {
            assert!(is_telemetry_internal(target), "{target} should be internal");
        }
    }

    #[test]
    fn application_crates_are_not_internal() {
        for target in [
            "charter",
            "cli::telemetry",
            "server::handlers::records",
            "db::postgres",
            "queue::worker",
            "sqlx::query",
            "axum::routing",
        ] {
            assert!(
                !is_telemetry_internal(target),
                "{target} should not be internal"
            );
        }
    }

    #[test]
    fn crate_matching_respects_name_boundaries() {
        for target in ["hyperfine", "h2o", "towerify", "tonicity", "opentelemetryx"] {
            assert!(
                !is_telemetry_internal(target),
                "{target} shares a prefix but is a different crate"
            );
        }
    }

    #[test]
    fn only_sdk_warnings_and_errors_are_taken_over_by_the_reporter() {
        // Metadata can't be constructed directly, so drive the level check
        // through real callsites instead.
        let seen = Arc::new(Mutex::new(Vec::new()));

        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(Recorder {
                seen: Arc::clone(&seen),
            }),
            || {
                tracing::error!(name: "Export", target: "opentelemetry_sdk", error = "boom");
                tracing::warn!(name: "Queue", target: "opentelemetry_sdk", message = "full");
                tracing::info!(name: "Start", target: "opentelemetry_sdk", message = "up");
                tracing::error!(target: "server::handlers", "a real error");
            },
        );

        let recorded = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(
            recorded,
            vec![
                ("opentelemetry_sdk".to_owned(), true),
                ("opentelemetry_sdk".to_owned(), true),
                ("opentelemetry_sdk".to_owned(), false),
                ("server::handlers".to_owned(), false),
            ]
        );
    }

    /// Records `(target, is_sdk_failure)` for every event it sees.
    struct Recorder {
        seen: Arc<Mutex<Vec<(String, bool)>>>,
    }

    impl<S: Subscriber> Layer<S> for Recorder {
        fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
            let meta = event.metadata();
            self.seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((meta.target().to_owned(), is_sdk_failure(meta)));
        }
    }

    fn failure(name: &str, detail: &str) -> Failure {
        Failure {
            name: Some(name.to_owned()),
            detail: Some(detail.to_owned()),
        }
    }

    #[test]
    fn the_first_failure_reports_immediately_with_nothing_suppressed() {
        let reporter = ExportFailureReporter::new("http://localhost:4317");
        assert_eq!(reporter.should_report(Instant::now()), Some(0));
    }

    #[test]
    fn failures_inside_the_window_are_counted_not_reported() {
        let reporter = ExportFailureReporter::new("http://localhost:4317");
        let start = Instant::now();

        assert_eq!(reporter.should_report(start), Some(0));
        for offset in [1, 2, 30, 59] {
            assert_eq!(
                reporter.should_report(start + Duration::from_secs(offset)),
                None,
                "a failure {offset}s in is still inside the quiet window"
            );
        }
        assert_eq!(reporter.suppressed.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn the_next_window_reports_the_suppressed_count_and_resets() {
        let reporter = ExportFailureReporter::new("http://localhost:4317");
        let start = Instant::now();

        assert_eq!(reporter.should_report(start), Some(0));
        for offset in 1..=9 {
            assert_eq!(
                reporter.should_report(start + Duration::from_secs(offset)),
                None
            );
        }

        assert_eq!(
            reporter.should_report(start + REPORT_INTERVAL),
            Some(9),
            "the window boundary itself reports"
        );
        assert_eq!(
            reporter.suppressed.load(Ordering::Relaxed),
            0,
            "the count resets so the next report is not cumulative"
        );
        assert_eq!(
            reporter.should_report(start + REPORT_INTERVAL + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn the_message_names_the_endpoint_and_absolves_the_process() {
        let line = message(
            "http://localhost:4317",
            &failure("BatchLogProcessor.ExportError", "Connection refused"),
            0,
        );

        assert!(line.contains("http://localhost:4317"));
        assert!(line.contains("BatchLogProcessor.ExportError"));
        assert!(line.contains("Connection refused"));
        assert!(
            line.contains("charter is unaffected"),
            "the line has to say the process is fine, or it reads as a charter failure: {line}"
        );
        assert!(
            !line.contains("suppressed"),
            "nothing was suppressed before the first report: {line}"
        );
    }

    #[test]
    fn the_message_carries_the_suppressed_count_when_there_is_one() {
        let line = message(
            "http://collector:4317",
            &failure("BatchSpanProcessor.ExportError", "timeout"),
            1451,
        );
        assert!(line.contains("1451 further failures suppressed"), "{line}");
    }

    #[test]
    fn a_failure_without_fields_still_renders() {
        let line = message("http://localhost:4317", &Failure::default(), 0);
        assert!(line.contains("no detail reported"), "{line}");
    }
}
