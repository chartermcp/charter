//! Fluent metric helpers.
//!
//! `Otel::counter("name")` / `histogram("name")` / `gauge("name")` return
//! short-lived builders that accumulate attributes and emit on a terminal
//! call (`inc`, `add`, `record`).
//!
//! Instruments are created lazily and cached by name, so emitting a metric
//! with the same name doesn't reallocate the underlying `OTel` instrument.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter};
use opentelemetry::{KeyValue, Value};
use opentelemetry_sdk::metrics::SdkMeterProvider;

/// Holds the meter plus per-name instrument caches.
pub(crate) struct MetricRegistry {
    meter: Meter,
    counters: RwLock<HashMap<Cow<'static, str>, Counter<u64>>>,
    histograms: RwLock<HashMap<Cow<'static, str>, Histogram<f64>>>,
    gauges: RwLock<HashMap<Cow<'static, str>, Gauge<f64>>>,
}

/// Instrumentation scope name for the meter (the library producing metrics,
/// not the service — `service.name` lives on the resource).
const INSTRUMENTATION_SCOPE: &str = "otel";

impl MetricRegistry {
    pub(crate) fn new(provider: &SdkMeterProvider, _service_name: &str) -> Arc<Self> {
        use opentelemetry::metrics::MeterProvider as _;
        Arc::new(Self {
            meter: provider.meter(INSTRUMENTATION_SCOPE),
            counters: RwLock::new(HashMap::new()),
            histograms: RwLock::new(HashMap::new()),
            gauges: RwLock::new(HashMap::new()),
        })
    }

    fn counter(&self, name: Cow<'static, str>) -> Counter<u64> {
        cached(&self.counters, name, |name| {
            self.meter.u64_counter(name).build()
        })
    }

    fn histogram(&self, name: Cow<'static, str>) -> Histogram<f64> {
        cached(&self.histograms, name, |name| {
            self.meter.f64_histogram(name).build()
        })
    }

    fn gauge(&self, name: Cow<'static, str>) -> Gauge<f64> {
        cached(&self.gauges, name, |name| {
            self.meter.f64_gauge(name).build()
        })
    }
}

/// Return the cached instrument, or build and store one on a miss.
///
/// A poisoned lock still holds the map. Recovering it keeps later emits on
/// the same instrument instead of crashing the caller.
fn cached<T: Clone>(
    map: &RwLock<HashMap<Cow<'static, str>, T>>,
    name: Cow<'static, str>,
    create: impl FnOnce(Cow<'static, str>) -> T,
) -> T {
    if let Some(existing) = read_cache(map).get(&name) {
        return existing.clone();
    }
    let instrument = create(name.clone());
    write_cache(map).entry(name).or_insert(instrument).clone()
}

fn read_cache<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_cache<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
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
