//! Closed metadata vocabulary: no URL, SQL, parameters, free text or payloads.
use crate::config::PerformanceLogConfig;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) const MAX_EVENT_BYTES: usize = 16 * 1024;
pub(crate) const MAX_DETAILS: usize = 24;
pub(crate) const MAX_BUFFERED_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum EventSource {
    Server,
    Client,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum EventKind {
    Boot,
    Request,
    DatabaseCompletion,
    Page,
    Loss,
    Shutdown,
    Background,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Operation {
    ManagementStatistics,
    Dashboard,
    ProviderRuntime,
    SelfHome,
    SelfStatistics,
    SelfCredit,
    Records,
    CostAnalysis,
    TerminalPersistence,
    Collector,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Outcome {
    Success,
    Failure,
    Timeout,
    Cancelled,
    Busy,
    Rejected,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ObservedDatabaseBackend {
    Sqlite,
    Postgres,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Stage {
    Admission,
    WriterAdmission,
    WriterByteWait,
    TerminalPreparationWait,
    ArtifactWait,
    TerminalBuild,
    WriterQueue,
    DatabaseQueue,
    Connection,
    Sql,
    Decode,
    Aggregate,
    Sort,
    Serialize,
    Http,
    DataProcessing,
    DomUpdate,
    SourceAssembly,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageTiming {
    pub stage: Stage,
    pub duration_us: u64,
    pub count: u64,
}

impl StageTiming {
    pub(crate) fn elapsed(stage: Stage, started: std::time::Instant) -> Self {
        Self {
            stage,
            duration_us: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
            count: 1,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PerformanceEvent {
    pub source: EventSource,
    pub kind: EventKind,
    pub operation: Operation,
    pub correlation_id: Option<Uuid>,
    pub parent_id: Option<Uuid>,
    pub server_correlation_id: Option<Uuid>,
    pub user_id: Option<i64>,
    pub reported_client_loss: Option<u64>,
    pub reported_client_loss_unconfirmed: bool,
    pub reported_client_loss_saturated: bool,
    pub outcome: Outcome,
    pub duration_us: u64,
    pub query_span_ms: Option<u64>,
    pub filter_kinds: u32,
    pub page_size: Option<u32>,
    pub returned_rows: Option<u64>,
    pub sql_count: Option<u64>,
    pub sql_duration_us: Option<u64>,
    pub database_pending_operations: u64,
    pub max_sql_duration_us: Option<u64>,
    pub sql_error_count: Option<u64>,
    pub overlapping_sql: bool,
    pub database_operation_id: Option<u64>,
    pub completed_after_caller: bool,
    pub database_backend: Option<ObservedDatabaseBackend>,
    pub stages: Vec<StageTiming>,
}

impl PerformanceEvent {
    pub(crate) fn summary(operation: Operation, duration_us: u64, outcome: Outcome) -> Self {
        Self {
            source: EventSource::Server,
            kind: EventKind::Request,
            operation,
            correlation_id: None,
            parent_id: None,
            server_correlation_id: None,
            user_id: None,
            reported_client_loss: None,
            reported_client_loss_unconfirmed: false,
            reported_client_loss_saturated: false,
            outcome,
            duration_us,
            query_span_ms: None,
            filter_kinds: 0,
            page_size: None,
            returned_rows: None,
            sql_count: None,
            sql_duration_us: None,
            database_pending_operations: 0,
            max_sql_duration_us: None,
            sql_error_count: None,
            overlapping_sql: false,
            database_operation_id: None,
            completed_after_caller: false,
            database_backend: None,
            stages: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub(crate) struct LossCounts {
    pub queue_full: u64,
    pub byte_limit: u64,
    pub invalid_event: u64,
    pub after_close: u64,
    pub io_unconfirmed: u64,
    pub shutdown_unconfirmed: u64,
}

#[derive(Serialize)]
pub(crate) struct CollectorMetadata<'a> {
    pub settings: &'a PerformanceLogConfig,
    pub losses: LossCounts,
    /// SIGKILL and host failure can lose an unobserved in-memory tail. This
    /// process cannot attest that prior boots had zero loss.
    pub previous_boot_tail_loss_unknown: bool,
    pub phase_durations_may_overlap: bool,
    pub sql_duration_is_database_cpu: bool,
    pub returned_rows_is_scanned_rows: bool,
}

#[derive(Serialize)]
pub(crate) struct StoredEvent<'a> {
    pub build_version: &'static str,
    pub instance_id: Uuid,
    pub boot_id: Uuid,
    pub utc_ms: i64,
    pub source: EventSource,
    pub kind: EventKind,
    pub operation: Operation,
    pub correlation_id: Option<Uuid>,
    pub parent_id: Option<Uuid>,
    pub server_correlation_id: Option<Uuid>,
    pub user_id: Option<i64>,
    pub reported_client_loss: Option<u64>,
    pub reported_client_loss_unconfirmed: bool,
    pub reported_client_loss_saturated: bool,
    pub outcome: Outcome,
    pub duration_us: u64,
    pub query_span_ms: Option<u64>,
    pub filter_kinds: u32,
    pub page_size: Option<u32>,
    pub returned_rows: Option<u64>,
    pub sql_count: Option<u64>,
    pub sql_duration_us: Option<u64>,
    pub database_pending_operations: u64,
    pub max_sql_duration_us: Option<u64>,
    pub sql_error_count: Option<u64>,
    pub overlapping_sql: bool,
    pub database_operation_id: Option<u64>,
    pub completed_after_caller: bool,
    pub database_backend: Option<ObservedDatabaseBackend>,
    pub slow_database: bool,
    pub stages: &'a [StageTiming],
    pub omitted_stages: usize,
    /// Missing instrumentation is unknown, rather than a measured zero.
    pub unavailable_stages: Vec<Stage>,
    pub collector: Option<CollectorMetadata<'a>>,
}

/// Serialization never allocates an unbounded output before enforcing the cap.
struct BoundedJson(Vec<u8>);
impl std::io::Write for BoundedJson {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) >= MAX_EVENT_BYTES {
            return Err(std::io::Error::other("performance event byte limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn encode(event: &StoredEvent<'_>) -> Option<Vec<u8>> {
    let mut writer = BoundedJson(Vec::with_capacity(1024));
    serde_json::to_writer(&mut writer, event).ok()?;
    writer.0.push(b'\n');
    Some(writer.0)
}
