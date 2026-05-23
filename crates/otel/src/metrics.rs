//! Fluent metric helpers.
//!
//! `Otel::counter("name")` / `histogram("name")` / `gauge("name")` return
//! short-lived builders that accumulate attributes and emit on a terminal
//! call (`inc`, `add`, `record`).
//!
//! Instruments are created lazily and cached behind a `DashMap`, so emitting
//! a metric with the same name doesn't reallocate the underlying `OTel`
//! instrument.

use std::borrow::Cow;
use std::sync::Arc;

use dashmap::DashMap;
use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter};
use opentelemetry::{KeyValue, Value};
use opentelemetry_sdk::metrics::SdkMeterProvider;

/// Holds the meter plus per-name instrument caches.
pub(crate) struct MetricRegistry {
    meter: Meter,
    counters: DashMap<Cow<'static, str>, Counter<u64>>,
    histograms: DashMap<Cow<'static, str>, Histogram<f64>>,
    gauges: DashMap<Cow<'static, str>, Gauge<f64>>,
}

/// The instrumentation scope name used when creating the meter. This is
/// the *instrumentation* identifier (the library producing the metrics),
/// not the service identifier — `service.name` is carried on the resource.
const INSTRUMENTATION_SCOPE: &str = "otel";

impl MetricRegistry {
    pub(crate) fn new(provider: &SdkMeterProvider, _service_name: &str) -> Arc<Self> {
        use opentelemetry::metrics::MeterProvider as _;
        Arc::new(Self {
            meter: provider.meter(INSTRUMENTATION_SCOPE),
            counters: DashMap::new(),
            histograms: DashMap::new(),
            gauges: DashMap::new(),
        })
    }

    fn counter(&self, name: Cow<'static, str>) -> Counter<u64> {
        if let Some(c) = self.counters.get(&name) {
            return c.clone();
        }
        let counter = self.meter.u64_counter(name.clone()).build();
        self.counters.entry(name).or_insert(counter).clone()
    }

    fn histogram(&self, name: Cow<'static, str>) -> Histogram<f64> {
        if let Some(h) = self.histograms.get(&name) {
            return h.clone();
        }
        let histogram = self.meter.f64_histogram(name.clone()).build();
        self.histograms.entry(name).or_insert(histogram).clone()
    }

    fn gauge(&self, name: Cow<'static, str>) -> Gauge<f64> {
        if let Some(g) = self.gauges.get(&name) {
            return g.clone();
        }
        let gauge = self.meter.f64_gauge(name.clone()).build();
        self.gauges.entry(name).or_insert(gauge).clone()
    }
}

/// Fluent builder for a counter measurement.
#[must_use = "counters do nothing until you call `.inc()` or `.add(n)`"]
pub struct CounterBuilder {
    registry: Arc<MetricRegistry>,
    name: Cow<'static, str>,
    attrs: Vec<KeyValue>,
}

impl CounterBuilder {
    pub(crate) fn new(registry: Arc<MetricRegistry>, name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            registry,
            name: name.into(),
            attrs: Vec::with_capacity(4),
        }
    }

    /// Attach a label. Accepts any value type that converts into an `OTel`
    /// `Value` (string, bool, i64, f64).
    pub fn attr(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        self.attrs.push(KeyValue::new(key, value.into()));
        self
    }

    /// Add `n` to the counter.
    pub fn add(self, n: u64) {
        let counter = self.registry.counter(self.name);
        counter.add(n, &self.attrs);
    }

    /// Add `1` to the counter.
    pub fn inc(self) {
        self.add(1);
    }
}

/// Fluent builder for a histogram measurement.
#[must_use = "histograms do nothing until you call `.record(value)`"]
pub struct HistogramBuilder {
    registry: Arc<MetricRegistry>,
    name: Cow<'static, str>,
    attrs: Vec<KeyValue>,
}

impl HistogramBuilder {
    pub(crate) fn new(registry: Arc<MetricRegistry>, name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            registry,
            name: name.into(),
            attrs: Vec::with_capacity(4),
        }
    }

    pub fn attr(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        self.attrs.push(KeyValue::new(key, value.into()));
        self
    }

    pub fn record(self, value: f64) {
        let histogram = self.registry.histogram(self.name);
        histogram.record(value, &self.attrs);
    }
}

/// Fluent builder for a gauge measurement.
#[must_use = "gauges do nothing until you call `.record(value)`"]
pub struct GaugeBuilder {
    registry: Arc<MetricRegistry>,
    name: Cow<'static, str>,
    attrs: Vec<KeyValue>,
}

impl GaugeBuilder {
    pub(crate) fn new(registry: Arc<MetricRegistry>, name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            registry,
            name: name.into(),
            attrs: Vec::with_capacity(4),
        }
    }

    pub fn attr(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        self.attrs.push(KeyValue::new(key, value.into()));
        self
    }

    pub fn record(self, value: f64) {
        let gauge = self.registry.gauge(self.name);
        gauge.record(value, &self.attrs);
    }
}
