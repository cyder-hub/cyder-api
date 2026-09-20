use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ProviderRuntimeWindow {
    #[serde(rename = "15m")]
    FifteenMinutes,
    #[default]
    #[serde(rename = "1h")]
    OneHour,
    #[serde(rename = "6h")]
    SixHours,
    #[serde(rename = "24h")]
    TwentyFourHours,
}

impl ProviderRuntimeWindow {
    pub const fn duration_seconds(self) -> u64 {
        match self {
            Self::FifteenMinutes => 900,
            Self::OneHour => 3_600,
            Self::SixHours => 21_600,
            Self::TwentyFourHours => 86_400,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsWorkerTickResult {
    pub processed: u64,
    pub skipped: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsReconciliationParams {
    pub start_time: i64,
    pub end_time: i64,
    pub limit: usize,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsReconciliationSummary {
    pub scanned: usize,
    pub ingested: usize,
    pub skipped: usize,
    pub failed: usize,
    pub oldest_uningested: Option<i64>,
    pub newest_uningested: Option<i64>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsRepairParams {
    pub start_time: i64,
    pub end_time: i64,
    pub limit: usize,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsRepairSummary {
    pub requested_start_time: i64,
    pub requested_end_time: i64,
    pub expanded_ingest_start_time: i64,
    pub expanded_ingest_end_time: i64,
    pub deleted_ingest_markers: usize,
    pub deleted_request_rollups: usize,
    pub deleted_usage_rollups: usize,
    pub reconciliation: MetricsReconciliationSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsIngestStatus {
    pub ingested_request_record_count: i64,
    pub pending_reconciliation_count: Option<i64>,
    pub generated_at: i64,
    pub repair_in_progress: bool,
}
