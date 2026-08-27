use serde::{Deserialize, Serialize};
use std::time::Duration;

const fn default_cost_analysis_reconciliation_batch_size() -> usize {
    500
}

const fn default_cost_analysis_reconciliation_worker_interval_seconds() -> u64 {
    60
}

const fn default_cost_analysis_reconciliation_safety_lag_seconds() -> u64 {
    5
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CostAnalysisConfig {
    #[serde(default = "default_cost_analysis_reconciliation_batch_size")]
    pub reconciliation_batch_size: usize,
    #[serde(default = "default_cost_analysis_reconciliation_worker_interval_seconds")]
    pub reconciliation_worker_interval_seconds: u64,
    #[serde(default = "default_cost_analysis_reconciliation_safety_lag_seconds")]
    pub reconciliation_safety_lag_seconds: u64,
}

impl Default for CostAnalysisConfig {
    fn default() -> Self {
        Self {
            reconciliation_batch_size: default_cost_analysis_reconciliation_batch_size(),
            reconciliation_worker_interval_seconds:
                default_cost_analysis_reconciliation_worker_interval_seconds(),
            reconciliation_safety_lag_seconds:
                default_cost_analysis_reconciliation_safety_lag_seconds(),
        }
    }
}

impl CostAnalysisConfig {
    pub const MIN_RECONCILIATION_BATCH_SIZE: usize = 1;
    pub const MAX_RECONCILIATION_BATCH_SIZE: usize = 5_000;
    pub const MIN_RECONCILIATION_WORKER_INTERVAL_SECONDS: u64 = 1;
    pub const MAX_RECONCILIATION_WORKER_INTERVAL_SECONDS: u64 = 3_600;
    pub const MAX_RECONCILIATION_SAFETY_LAG_SECONDS: u64 = 300;

    pub fn validate(&self) -> Result<(), String> {
        if !(Self::MIN_RECONCILIATION_BATCH_SIZE..=Self::MAX_RECONCILIATION_BATCH_SIZE)
            .contains(&self.reconciliation_batch_size)
        {
            return Err(format!(
                "cost_analysis.reconciliation_batch_size must be in {}..={}",
                Self::MIN_RECONCILIATION_BATCH_SIZE,
                Self::MAX_RECONCILIATION_BATCH_SIZE
            ));
        }
        if !(Self::MIN_RECONCILIATION_WORKER_INTERVAL_SECONDS
            ..=Self::MAX_RECONCILIATION_WORKER_INTERVAL_SECONDS)
            .contains(&self.reconciliation_worker_interval_seconds)
        {
            return Err(format!(
                "cost_analysis.reconciliation_worker_interval_seconds must be in {}..={}",
                Self::MIN_RECONCILIATION_WORKER_INTERVAL_SECONDS,
                Self::MAX_RECONCILIATION_WORKER_INTERVAL_SECONDS
            ));
        }
        if self.reconciliation_safety_lag_seconds > Self::MAX_RECONCILIATION_SAFETY_LAG_SECONDS {
            return Err(format!(
                "cost_analysis.reconciliation_safety_lag_seconds must be in 0..={}",
                Self::MAX_RECONCILIATION_SAFETY_LAG_SECONDS
            ));
        }
        Ok(())
    }

    pub const fn reconciliation_worker_interval(&self) -> Duration {
        Duration::from_secs(self.reconciliation_worker_interval_seconds)
    }

    pub const fn reconciliation_safety_lag(&self) -> Duration {
        Duration::from_secs(self.reconciliation_safety_lag_seconds)
    }
}
