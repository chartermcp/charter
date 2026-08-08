//! A recording [`Telemetry`] test double.
//!
//! [`Recorder`] replaces a live OTLP collector in tests: every span,
//! counter, histogram, and gauge call lands in an in-memory buffer with a
//! query API built for assertions.

use std::sync::Arc;

use crate::telemetry::{self, ScopeSink, lock};
use crate::{
    DbOperation, DbQueryMetric, Handle, HttpRequestMetric, Scope, Telemetry, TraceContext,
};

/// One recorded telemetry call.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A counter was incremented.
    Counter {
        /// The counter name.
        name: String,
        /// The amount added.
        value: u64,
        /// Attributes attached to the increment.
        attrs: Vec<(String, String)>,
    },
    /// A histogram value was recorded.
    Histogram {
        /// The histogram name.
        name: String,
        /// The recorded value.
        value: f64,
        /// Attributes attached to the recording.
        attrs: Vec<(String, String)>,
    },
    /// A gauge was set.
    Gauge {
        /// The gauge name.
        name: String,
        /// The value the gauge was set to.
        value: f64,
        /// Attributes attached to the recording.
        attrs: Vec<(String, String)>,
    },
    /// A span was opened. `attrs` is a snapshot taken at query time, of
    /// every attribute set on the [`Scope`] so far.
    Span {
        /// The span name.
        name: String,
        /// Attributes set on the span so far.
        attrs: Vec<(String, String)>,
    },
}

/// Record for an in-flight or completed span; attributes live behind a
/// lockable cell so a [`Scope`] handed out earlier can keep mutating them.
#[derive(Debug, Clone)]
struct SpanRecord {
    name: String,
    attrs: Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

#[derive(Debug, Clone)]
enum Recorded {
    Counter {
        name: String,
        value: u64,
        attrs: Vec<(String, String)>,
    },
    Histogram {
        name: String,
        value: f64,
        attrs: Vec<(String, String)>,
    },
    Gauge {
        name: String,
        value: f64,
        attrs: Vec<(String, String)>,
    },
    Span(SpanRecord),
}

impl Recorded {
    fn to_event(&self) -> Event {
        match self {
            Self::Counter { name, value, attrs } => Event::Counter {
                name: name.clone(),
                value: *value,
                attrs: attrs.clone(),
            },
            Self::Histogram { name, value, attrs } => Event::Histogram {
                name: name.clone(),
                value: *value,
                attrs: attrs.clone(),
            },
            Self::Gauge { name, value, attrs } => Event::Gauge {
                name: name.clone(),
                value: *value,
                attrs: attrs.clone(),
            },
            Self::Span(record) => Event::Span {
                name: record.name.clone(),
                attrs: lock(&record.attrs).clone(),
            },
        }
    }
}

/// A recorded span, returned by [`Recorder::span_named`] / [`Recorder::spans`].
#[derive(Debug, Clone)]
pub struct RecordedSpan {
    name: String,
    attrs: Vec<(String, String)>,
}

impl RecordedSpan {
    /// The span name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The value of an attribute set on this span, if any.
    #[must_use]
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// The sink a [`Recorder`]-issued [`Scope`] reports attribute changes to.
#[derive(Debug)]
struct SpanSink {
    attrs: Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

impl ScopeSink for SpanSink {
    fn set(&self, key: &'static str, value: String) {
        let mut attrs = lock(&self.attrs);
        if let Some(existing) = attrs.iter_mut().find(|(k, _)| k == key) {
            existing.1 = value;
        } else {
            attrs.push((key.to_owned(), value));
        }
    }
}

/// A [`Telemetry`] implementation that records every call for assertions,
/// instead of exporting to a collector.
#[derive(Debug, Clone, Default)]
pub struct Recorder {
    events: Arc<std::sync::Mutex<Vec<Recorded>>>,
}

impl Recorder {
    /// Create an empty recorder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A [`Handle`] sharing this recorder's buffer — clone the handle into
    /// `AppState`/`JobContext` and keep the original `Recorder` for
    /// assertions.
    #[must_use]
    pub fn handle(&self) -> Handle {
        Arc::new(self.clone())
    }

    /// Every event recorded so far, oldest first.
    #[must_use]
    pub fn events(&self) -> Vec<Event> {
        lock(&self.events).iter().map(Recorded::to_event).collect()
    }

    /// The sum of `value` across every `Counter` event with this name.
    #[must_use]
    pub fn counter_total(&self, name: &str) -> u64 {
        lock(&self.events)
            .iter()
            .filter_map(|e| match e {
                Recorded::Counter { name: n, value, .. } => (n == name).then_some(*value),
                Recorded::Histogram { .. } | Recorded::Gauge { .. } | Recorded::Span(_) => None,
            })
            .sum()
    }

    /// Every `value` recorded on `Histogram` events with this name, in
    /// recording order.
    #[must_use]
    pub fn histogram_values(&self, name: &str) -> Vec<f64> {
        lock(&self.events)
            .iter()
            .filter_map(|e| match e {
                Recorded::Histogram { name: n, value, .. } => (n == name).then_some(*value),
                Recorded::Counter { .. } | Recorded::Gauge { .. } | Recorded::Span(_) => None,
            })
            .collect()
    }

    /// The most recently recorded value of the gauge named `name`, if any
    /// (last-write-wins).
    #[must_use]
    pub fn gauge_value(&self, name: &str) -> Option<f64> {
        lock(&self.events).iter().rev().find_map(|e| match e {
            Recorded::Gauge { name: n, value, .. } => (n == name).then_some(*value),
            Recorded::Counter { .. } | Recorded::Histogram { .. } | Recorded::Span(_) => None,
        })
    }

    /// The value of `key` on the first `Counter`, `Histogram`, or `Gauge`
    /// event named `name`.
    #[must_use]
    pub fn metric_attr(&self, name: &str, key: &str) -> Option<String> {
        lock(&self.events).iter().find_map(|e| {
            let attrs = match e {
                Recorded::Counter { name: n, attrs, .. }
                | Recorded::Histogram { name: n, attrs, .. }
                | Recorded::Gauge { name: n, attrs, .. } => (n == name).then_some(attrs),
                Recorded::Span(_) => None,
            }?;
            attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        })
    }

    /// The first recorded span named `name`, with its attributes as of now.
    #[must_use]
    pub fn span_named(&self, name: &str) -> Option<RecordedSpan> {
        lock(&self.events).iter().find_map(|e| match e {
            Recorded::Span(record) if record.name == name => Some(RecordedSpan {
                name: record.name.clone(),
                attrs: lock(&record.attrs).clone(),
            }),
            Recorded::Span(_)
            | Recorded::Counter { .. }
            | Recorded::Histogram { .. }
            | Recorded::Gauge { .. } => None,
        })
    }

    /// Every recorded span, in creation order, with attributes as of now.
    #[must_use]
    pub fn spans(&self) -> Vec<RecordedSpan> {
        lock(&self.events)
            .iter()
            .filter_map(|e| match e {
                Recorded::Span(record) => Some(RecordedSpan {
                    name: record.name.clone(),
                    attrs: lock(&record.attrs).clone(),
                }),
                Recorded::Counter { .. } | Recorded::Histogram { .. } | Recorded::Gauge { .. } => {
                    None
                }
            })
            .collect()
    }

    /// Discard every recorded event.
    pub fn clear(&self) {
        lock(&self.events).clear();
    }

    fn push(&self, event: Recorded) {
        lock(&self.events).push(event);
    }

    /// Build a fresh span, appending its `Span` event immediately.
    fn new_span(&self, name: &str) -> Scope {
        self.new_span_from(name, telemetry::dynamic_span(name))
    }

    /// As [`Recorder::new_span`], over an already-built span (`linked_span`,
    /// whose remote parent must be set first).
    fn new_span_from(&self, name: &str, span: tracing::Span) -> Scope {
        let attrs = Arc::new(std::sync::Mutex::new(Vec::new()));
        self.push(Recorded::Span(SpanRecord {
            name: name.to_owned(),
            attrs: Arc::clone(&attrs),
        }));
        Scope::with_sink(span, Arc::new(SpanSink { attrs }))
    }

    fn record_metric(
        &self,
        name: &'static str,
        n: u64,
        v: Option<f64>,
        attrs: &[(&'static str, &str)],
    ) {
        let owned = owned_attrs(attrs);
        if let Some(value) = v {
            self.push(Recorded::Histogram {
                name: name.to_owned(),
                value,
                attrs: owned,
            });
        } else {
            self.push(Recorded::Counter {
                name: name.to_owned(),
                value: n,
                attrs: owned,
            });
        }
    }
}

fn owned_attrs(attrs: &[(&'static str, &str)]) -> Vec<(String, String)> {
    attrs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

impl Telemetry for Recorder {
    fn http_span(&self, method: &str, route: &str) -> Scope {
        let scope = self.new_span(&format!("{method} {route}"));
        telemetry::tag_http_span(&scope, method, route);
        scope
    }

    fn resource_span(&self, action: &str, resource: &str) -> Scope {
        let scope = self.new_span(&format!("charter.handler.{action}"));
        telemetry::tag_resource_span(&scope, action, resource);
        scope
    }

    fn db_span(&self, op: DbOperation, table: Option<&str>) -> Scope {
        let scope = self.new_span(op.span_name());
        telemetry::tag_db_span(&scope, op, table);
        scope
    }

    /// Approximates "the active span" as the most recently opened one,
    /// since a `Recorder` can't see `tracing::Span::current()`. Holds for
    /// charter's real call order; if an outer span is enriched after an
    /// inner one opens, assertions should use `spans()` instead.
    fn current(&self) -> Scope {
        let recorded = lock(&self.events).iter().rev().find_map(|e| match e {
            Recorded::Span(record) => Some(Arc::clone(&record.attrs)),
            Recorded::Counter { .. } | Recorded::Histogram { .. } | Recorded::Gauge { .. } => None,
        });
        recorded.map_or_else(
            || Scope::new(tracing::Span::current()),
            |attrs| Scope::with_sink(tracing::Span::current(), Arc::new(SpanSink { attrs })),
        )
    }

    fn record_http_request(&self, m: &HttpRequestMetric<'_>) {
        let attrs = telemetry::http_request_attrs(m);
        let borrowed: Vec<(&'static str, &str)> =
            attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.add_to_counter(telemetry::METRIC_HTTP_REQUESTS, 1, &borrowed);
        self.record_histogram(
            telemetry::METRIC_HTTP_REQUEST_DURATION,
            telemetry::duration_ms(m.duration),
            &borrowed,
        );
    }

    fn record_db_query(&self, m: &DbQueryMetric<'_>) {
        let attrs = telemetry::db_query_attrs(m);
        let borrowed: Vec<(&'static str, &str)> =
            attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.add_to_counter(telemetry::METRIC_DB_QUERIES, 1, &borrowed);
        self.record_histogram(
            telemetry::METRIC_DB_QUERY_DURATION,
            telemetry::duration_ms(m.duration),
            &borrowed,
        );
    }

    fn add_to_counter(&self, name: &'static str, n: u64, attrs: &[(&'static str, &str)]) {
        self.record_metric(name, n, None, attrs);
    }

    fn record_histogram(&self, name: &'static str, v: f64, attrs: &[(&'static str, &str)]) {
        self.record_metric(name, 0, Some(v), attrs);
    }

    fn set_gauge(&self, name: &'static str, v: f64, attrs: &[(&'static str, &str)]) {
        self.push(Recorded::Gauge {
            name: name.to_owned(),
            value: v,
            attrs: owned_attrs(attrs),
        });
    }

    fn trace_context(&self) -> Option<TraceContext> {
        telemetry::trace_context_from_current()
    }

    fn linked_span(&self, name: &str, cx: &TraceContext) -> Scope {
        self.new_span_from(name, telemetry::build_linked_span(name, cx))
    }

    fn capture_sql(&self) -> bool {
        false
    }

    fn shutdown(&self) {}
}
