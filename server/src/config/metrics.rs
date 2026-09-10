use serde::{Deserialize, Serialize};

pub const METRICS_ROLLUP_BUCKET_SECONDS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetricsConfig {
    #[serde(default = "default_metrics_enabled")]
    pub enabled: bool,
    #[serde(default = "default_metrics_rollup_bucket_seconds")]
    pub rollup_bucket_seconds: u64,
    #[serde(default = "default_metrics_ingest_batch_size")]
    pub ingest_batch_size: usize,
    #[serde(default = "default_metrics_reconciliation_batch_size")]
    pub reconciliation_batch_size: usize,
    #[serde(default = "default_metrics_provider_runtime_default_window_seconds")]
    pub provider_runtime_default_window_seconds: u64,
    #[serde(default = "default_metrics_request_record_query_fallback_enabled")]
    pub request_record_query_fallback_enabled: bool,
    #[serde(default = "default_metrics_reconciliation_worker_interval_seconds")]
    pub reconciliation_worker_interval_seconds: u64,
    #[serde(default = "default_metrics_reconciliation_worker_recent_window_seconds")]
    pub reconciliation_worker_recent_window_seconds: u64,
    #[serde(default = "default_metrics_reconciliation_worker_safety_lag_seconds")]
    pub reconciliation_worker_safety_lag_seconds: u64,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            enabled: default_metrics_enabled(),
            rollup_bucket_seconds: default_metrics_rollup_bucket_seconds(),
            ingest_batch_size: default_metrics_ingest_batch_size(),
            reconciliation_batch_size: default_metrics_reconciliation_batch_size(),
            provider_runtime_default_window_seconds:
                default_metrics_provider_runtime_default_window_seconds(),
            request_record_query_fallback_enabled:
                default_metrics_request_record_query_fallback_enabled(),
            reconciliation_worker_interval_seconds:
                default_metrics_reconciliation_worker_interval_seconds(),
            reconciliation_worker_recent_window_seconds:
                default_metrics_reconciliation_worker_recent_window_seconds(),
            reconciliation_worker_safety_lag_seconds:
                default_metrics_reconciliation_worker_safety_lag_seconds(),
        }
    }
}

impl MetricsConfig {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.rollup_bucket_seconds != METRICS_ROLLUP_BUCKET_SECONDS {
            return Err(format!(
                "metrics.rollup_bucket_seconds must be {METRICS_ROLLUP_BUCKET_SECONDS}"
            ));
        }
        Ok(())
    }
}

fn default_metrics_enabled() -> bool {
    true
}

fn default_metrics_rollup_bucket_seconds() -> u64 {
    METRICS_ROLLUP_BUCKET_SECONDS
}

fn default_metrics_ingest_batch_size() -> usize {
    500
}

fn default_metrics_reconciliation_batch_size() -> usize {
    500
}

fn default_metrics_provider_runtime_default_window_seconds() -> u64 {
    3_600
}

fn default_metrics_request_record_query_fallback_enabled() -> bool {
    true
}

fn default_metrics_reconciliation_worker_interval_seconds() -> u64 {
    60
}

fn default_metrics_reconciliation_worker_recent_window_seconds() -> u64 {
    3_600
}

fn default_metrics_reconciliation_worker_safety_lag_seconds() -> u64 {
    5
}
