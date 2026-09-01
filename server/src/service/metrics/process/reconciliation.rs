use std::{
    fmt,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use prometheus_client::{
    collector::Collector,
    encoding::{DescriptorEncoder, EncodeMetric},
    metrics::gauge::ConstGauge,
    registry::Unit,
};

#[derive(Debug, Default)]
pub(super) struct ReconciliationLastTick {
    timestamp_seconds_bits: AtomicU64,
    observed: AtomicBool,
}

impl ReconciliationLastTick {
    pub(super) fn set_milliseconds(&self, timestamp_ms: i64) -> bool {
        if timestamp_ms < 0 {
            return false;
        }
        self.timestamp_seconds_bits
            .store((timestamp_ms as f64 / 1_000.0).to_bits(), Ordering::Release);
        self.observed.store(true, Ordering::Release);
        true
    }
}

impl Collector for ReconciliationLastTick {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), fmt::Error> {
        if !self.observed.load(Ordering::Acquire) {
            return Ok(());
        }
        let timestamp_seconds = f64::from_bits(self.timestamp_seconds_bits.load(Ordering::Acquire));
        let metric = ConstGauge::new(timestamp_seconds);
        let unit = Unit::Seconds;
        let metric_encoder = encoder.encode_descriptor(
            "metrics_reconciliation_last_tick_timestamp",
            "Unix timestamp of the last completed historical metrics reconciliation worker tick",
            Some(&unit),
            metric.metric_type(),
        )?;
        metric.encode(metric_encoder)
    }
}
