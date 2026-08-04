//! Guards against telemetry-induced telemetry.
//!
//! # The loop this module exists to break
//!
//! The OTLP exporters are `tonic` gRPC clients. Exporting a batch means real
//! HTTP/2 traffic, and `h2`/`hyper`/`tonic` narrate that traffic with
//! `tracing` spans and events — one per frame, per flush, per window update.
//!
//! The OpenTelemetry SDK knows this and guards its batch-processor threads with
//! `Context::enter_telemetry_suppressed_scope()`, so log records emitted
//! *there* are dropped rather than re-queued. But that guard is thread-local,
//! and the actual socket I/O does not run on those threads — it runs on the
//! reactor driving the tonic channel, which in charter's case is the CLI's
//! dedicated export runtime. Nothing suppresses anything there.
//!
//! So without this module every h2 frame event became a log record, which was
//! batched and exported over h2, which emitted more frame events. Measured on
//! `charter migrate -vv` against a refused collector: **1,075,925 stderr lines
//! and 368 MB in 30 seconds**, versus 1 line with telemetry off. The batches
//! were 90 KB of log records describing the transmission of log records.
//!
//! [`is_telemetry_internal`] is the cut. Events from the telemetry pipeline's
//! own dependencies never reach the OTLP bridge or the OpenTelemetry trace layer, so an
//! export can no longer generate the traffic for the next one.
//!
//! # Reporting failures without becoming the noise
//!
//! Cutting the loop still leaves the SDK's own diagnostics, which report every
//! failed batch: 96 raw `BatchLogProcessor.ExportError` lines in a 30-second
//! run against a collector that simply was not there. That volume buries the
//! one line an operator actually needs, and the raw gRPC text ("transport
//! error: tcp connect error: Connection refused") reads like charter failed
//! rather than like charter's telemetry sidecar failed.
//!
//! [`ExportFailureReporter`] takes ownership of those events: one line on the
//! first failure naming the endpoint and stating the process is unaffected,
//! then at most one line per [`REPORT_INTERVAL`] carrying the count of what
//! was suppressed in between.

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
/// `opentelemetry_sdk` is listed separately even though `opentelemetry` looks
/// like it should cover it: these targets come from `env!("CARGO_PKG_NAME")`,
/// and that package is named with an *underscore* while its siblings
/// (`opentelemetry-otlp`, `opentelemetry-appender-tracing`) use hyphens.
/// [`is_crate`] treats `-` as a name boundary but not `_`, because `_` is a
/// legal character inside a crate name — so the hyphenated siblings are
/// covered by the `opentelemetry` entry and the underscored one is not.
const OTEL_CRATES: [&str; 2] = ["opentelemetry", "opentelemetry_sdk"];

/// The transport stack the exporters run on, which narrates every HTTP/2
/// frame it sends — including the frames carrying the telemetry itself.
///
/// `hyper_util` is listed separately from `hyper` for the same
/// name-boundary reason: they are distinct crates.
const TRANSPORT_CRATES: [&str; 5] = ["tonic", "hyper", "hyper_util", "h2", "tower"];

/// Whether `target` names `krate` or a module inside it.
///
/// Boundary-aware rather than a bare `starts_with`, which would swallow any
/// unrelated crate sharing a prefix — `hyperfine` is not `hyper`, and a naive
/// prefix test would silently stop exporting its logs.
///
/// Both separators are required: `::` for module paths (`h2::proto::streams`),
/// and `-` because the SDK's own diagnostics set `target` from
/// `env!("CARGO_PKG_NAME")`, which keeps the hyphen (`opentelemetry-sdk`,
/// `opentelemetry-otlp`).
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
/// must not be fed back into it.
///
/// See the module docs: bridging these is what turned a refused connection
/// into 368 MB of stderr.
pub(crate) fn is_telemetry_internal(target: &str) -> bool {
    is_otel(target) || TRANSPORT_CRATES.iter().any(|krate| is_crate(target, krate))
}

/// Whether this is an OpenTelemetry SDK failure diagnostic that
/// [`ExportFailureReporter`] reports in throttled form.
///
/// Deliberately narrower than [`is_telemetry_internal`] in two ways. Only the
/// OpenTelemetry crates: `h2` and `hyper` lines at `-vv` are ordinary
/// dependency logs the operator asked for, and quieting those belongs in the
/// CLI's filter, not here. And only `WARN`/`ERROR`: the SDK's `debug`/`info`
/// diagnostics are low-volume and still worth seeing verbatim.
fn is_sdk_failure(meta: &Metadata<'_>) -> bool {
    is_otel(meta.target()) && *meta.level() <= Level::WARN
}

/// The per-layer filter predicate for the `fmt` layer.
///
/// Suppresses exactly the events [`ExportFailureReporter`] re-emits in
/// throttled form, so a failing collector produces one line rather than one
/// per failed batch.
pub(crate) fn fmt_allows(meta: &Metadata<'_>) -> bool {
    !is_sdk_failure(meta)
}

/// The per-layer filter predicate for the OTLP layers (trace bridge and log
/// bridge).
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
            // `error` is what the export paths carry; `message` is what the
            // lifecycle warnings (queue-full, emit-after-shutdown) carry.
            // Whichever arrives first wins, so an event with both keeps the
            // more specific one.
            "error" | "message" if self.detail.is_none() => {
                self.detail = Some(value.to_owned());
            }
            _ => {}
        }
    }
}

/// Render the operator-facing line for a failure.
///
/// Split out from [`ExportFailureReporter::on_event`] so the wording is unit
/// testable without installing a subscriber — `install_tracing_subscriber` can
/// only run once per process, which puts the assembled layer stack out of
/// reach of ordinary tests.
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
    /// Build a reporter for the collector at `endpoint`, which is named in
    /// every line it writes — an operator seeing "export is failing" needs to
    /// know *where* charter was trying to send it.
    pub(crate) fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            suppressed: AtomicU64::new(0),
            last_report: Mutex::new(None),
        }
    }

    /// Decide whether this failure gets a line, returning how many were
    /// suppressed since the last one.
    ///
    /// Takes `now` rather than reading the clock so the throttle can be tested
    /// across a 60-second window without a test that sleeps for 60 seconds.
    ///
    /// A poisoned lock is recovered rather than propagated: this runs inside
    /// `on_event`, where a panic would unwind through the subscriber on some
    /// unrelated thread's logging call.
    fn should_report(&self, now: Instant) -> Option<u64> {
        // The guard is confined to this block so it is released before the
        // counter is touched — holding it across the atomics would serialize
        // every failing export behind one mutex for no benefit.
        let report = {
            let mut last = self
                .last_report
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            match *last {
                Some(prev) if now.duration_since(prev) < REPORT_INTERVAL => false,
                // Both the first failure ever and the first after a quiet
                // window report, the latter carrying everything skipped in
                // between.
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

        // Written straight to the handle rather than through `tracing`:
        // re-entering the subscriber from inside `on_event` is exactly the
        // recursion this module exists to prevent. `writeln!` on a locked
        // handle instead of `eprintln!` also keeps `clippy::print_stderr`
        // satisfied — the same trade `crates/cli/src/output.rs` makes.
        //
        // A failed write is dropped: stderr being broken is not a reason to
        // do anything louder about a telemetry hiccup.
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
            // The real target the SDK emits under — underscore, not hyphen.
            // Getting this wrong is silent: the loop stays open and the
            // reporter never fires.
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
        // A bare `starts_with` would classify all of these as pipeline
        // internals and silently stop exporting their logs.
        for target in ["hyperfine", "h2o", "towerify", "tonicity", "opentelemetryx"] {
            assert!(
                !is_telemetry_internal(target),
                "{target} shares a prefix but is a different crate"
            );
        }
    }

    #[test]
    fn only_sdk_warnings_and_errors_are_taken_over_by_the_reporter() {
        // `Metadata` can't be constructed outside `tracing`, so drive the
        // level half of the predicate through the callsites the macros make.
        let seen = Arc::new(Mutex::new(Vec::new()));

        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(Recorder {
                seen: Arc::clone(&seen),
            }),
            || {
                // `name:` first, then `target:` — the argument order the
                // SDK's own `otel_error!`/`otel_warn!` macros expand to.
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
    ///
    /// Owns its buffer through an `Arc` rather than borrowing one: `Layer`
    /// carries a `'static` bound, so a lifetime parameter here would not
    /// satisfy the impl.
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
