use std::collections::BTreeMap;

use super::RequestRecordId;

pub const RECENT_EVIDENCE_GAP_LIMIT: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubmissionSequence(u64);

impl SubmissionSequence {
    pub const fn new(value: u64) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvidenceGapReason {
    FreezeInvalid,
    CanonicalEncodingFailed,
    EnvelopeExceedsBufferBudget,
    BufferBudgetExhausted,
    AdmissionWaitersFull,
    AdmissionTimeout,
    WriterNotAccepting,
    RetryExhausted,
    PermanentPersistenceError,
    ConflictingTerminal,
    RecordWithoutReceipt,
    WorkerPanicked,
    AdmissionTaskUnavailable,
}

impl EvidenceGapReason {
    pub const ALL: [Self; 13] = [
        Self::FreezeInvalid,
        Self::CanonicalEncodingFailed,
        Self::EnvelopeExceedsBufferBudget,
        Self::BufferBudgetExhausted,
        Self::AdmissionWaitersFull,
        Self::AdmissionTimeout,
        Self::WriterNotAccepting,
        Self::RetryExhausted,
        Self::PermanentPersistenceError,
        Self::ConflictingTerminal,
        Self::RecordWithoutReceipt,
        Self::WorkerPanicked,
        Self::AdmissionTaskUnavailable,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FreezeInvalid => "freeze_invalid",
            Self::CanonicalEncodingFailed => "canonical_encoding_failed",
            Self::EnvelopeExceedsBufferBudget => "envelope_exceeds_buffer_budget",
            Self::BufferBudgetExhausted => "buffer_budget_exhausted",
            Self::AdmissionWaitersFull => "admission_waiters_full",
            Self::AdmissionTimeout => "admission_timeout",
            Self::WriterNotAccepting => "writer_not_accepting",
            Self::RetryExhausted => "retry_exhausted",
            Self::PermanentPersistenceError => "permanent_persistence_error",
            Self::ConflictingTerminal => "conflicting_terminal",
            Self::RecordWithoutReceipt => "record_without_receipt",
            Self::WorkerPanicked => "worker_panicked",
            Self::AdmissionTaskUnavailable => "admission_task_unavailable",
        }
    }

    pub const fn is_writer_rejection(self) -> bool {
        matches!(
            self,
            Self::EnvelopeExceedsBufferBudget
                | Self::BufferBudgetExhausted
                | Self::AdmissionWaitersFull
                | Self::AdmissionTimeout
                | Self::WriterNotAccepting
                | Self::AdmissionTaskUnavailable
        )
    }

    pub const fn is_database_gap(self) -> bool {
        matches!(
            self,
            Self::RetryExhausted
                | Self::PermanentPersistenceError
                | Self::ConflictingTerminal
                | Self::RecordWithoutReceipt
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvidenceErrorCategory {
    RuntimeQueueFull,
    AcquireTimeout,
    PoolAcquire,
    OperationDeadline,
    ResultChannelClosed,
    Connection,
    Execution,
    SerializationFailure,
    SqliteBusy,
    Constraint,
    Validation,
    Encoding,
    ReadOnly,
    Query,
    Shutdown,
    Invariant,
    UnknownSafe,
}

impl EvidenceErrorCategory {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 17] = [
        Self::RuntimeQueueFull,
        Self::AcquireTimeout,
        Self::PoolAcquire,
        Self::OperationDeadline,
        Self::ResultChannelClosed,
        Self::Connection,
        Self::Execution,
        Self::SerializationFailure,
        Self::SqliteBusy,
        Self::Constraint,
        Self::Validation,
        Self::Encoding,
        Self::ReadOnly,
        Self::Query,
        Self::Shutdown,
        Self::Invariant,
        Self::UnknownSafe,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeQueueFull => "runtime_queue_full",
            Self::AcquireTimeout => "acquire_timeout",
            Self::PoolAcquire => "pool_acquire",
            Self::OperationDeadline => "operation_deadline",
            Self::ResultChannelClosed => "result_channel_closed",
            Self::Connection => "connection",
            Self::Execution => "execution",
            Self::SerializationFailure => "serialization_failure",
            Self::SqliteBusy => "sqlite_busy",
            Self::Constraint => "constraint",
            Self::Validation => "validation",
            Self::Encoding => "encoding",
            Self::ReadOnly => "read_only",
            Self::Query => "query",
            Self::Shutdown => "shutdown",
            Self::Invariant => "invariant",
            Self::UnknownSafe => "unknown_safe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceSubmissionOutcome {
    Inserted,
    AlreadyPersisted,
    Conflict(EvidenceGapReason),
    Gap(EvidenceGapReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceGapSample {
    pub request_id: RequestRecordId,
    pub observed_at: i64,
    pub reason: EvidenceGapReason,
    pub attempt_count: u32,
    pub error_category: Option<EvidenceErrorCategory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EvidenceWriterLifecycle {
    #[default]
    Open,
    Draining,
    Closed,
    Failed,
}

impl EvidenceWriterLifecycle {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Draining => "DRAINING",
            Self::Closed => "CLOSED",
            Self::Failed => "FAILED",
        }
    }

    pub const fn accepting(self) -> bool {
        matches!(self, Self::Open)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceFlushReport {
    pub target_sequence: SubmissionSequence,
    pub completed_sequence: Option<SubmissionSequence>,
    pub inserted: u64,
    pub already_persisted: u64,
    pub conflicts: u64,
    pub gaps: u64,
    pub retry_attempts: u64,
    pub notification_completed: u64,
    pub notification_deferred: u64,
    pub notification_failed: u64,
    pub admission_waiters_high_water: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceDrainReport {
    pub target_sequence: Option<SubmissionSequence>,
    pub completed_sequence: Option<SubmissionSequence>,
    pub inserted: u64,
    pub already_persisted: u64,
    pub conflicts: u64,
    pub gaps: u64,
    pub notification_completed: u64,
    pub notification_deferred: u64,
    pub notification_failed: u64,
    pub elapsed_ms: u64,
    pub completed: bool,
    pub completed_count: usize,
    pub timed_out: bool,
    pub aborted: usize,
    pub unfinished: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EvidenceWriterSnapshot {
    pub lifecycle: EvidenceWriterLifecycle,
    pub queue_capacity: usize,
    pub queue_depth: usize,
    pub queue_high_water: usize,
    pub max_buffered_bytes: usize,
    pub buffered_bytes: usize,
    pub buffered_bytes_high_water: usize,
    pub admission_waiters: usize,
    pub admission_waiters_high_water: usize,
    pub in_flight: usize,
    pub in_flight_high_water: usize,
    pub enqueued: u64,
    pub inserted: u64,
    pub already_persisted: u64,
    pub conflicts: u64,
    pub retry_attempts: u64,
    pub retry_exhausted: u64,
    pub permanent_failures: u64,
    pub gap_total: u64,
    pub gaps_by_reason: BTreeMap<EvidenceGapReason, u64>,
    pub recent_gaps: Vec<EvidenceGapSample>,
    pub notification_pending: usize,
    pub notification_completed: u64,
    pub notification_deferred: u64,
    pub notification_failed: u64,
    pub finalizations_active: usize,
    pub finalizations_high_water: usize,
    pub worker_panics: u64,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
    pub last_recovery_at: Option<i64>,
    pub last_flush_report: Option<EvidenceFlushReport>,
    pub last_drain_report: Option<EvidenceDrainReport>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_zero_is_not_representable() {
        assert_eq!(SubmissionSequence::new(0), None);
        assert_eq!(SubmissionSequence::new(1).unwrap().get(), 1);
    }

    #[test]
    fn gap_and_error_categories_are_stable_safe_labels() {
        let gap_labels = EvidenceGapReason::ALL
            .map(EvidenceGapReason::as_str)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        let error_labels = EvidenceErrorCategory::ALL
            .map(EvidenceErrorCategory::as_str)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(gap_labels.len(), EvidenceGapReason::ALL.len());
        assert_eq!(error_labels.len(), EvidenceErrorCategory::ALL.len());
        assert!(gap_labels.iter().all(|label| {
            label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        }));
        assert!(error_labels.iter().all(|label| {
            label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        }));
        assert_eq!(RECENT_EVIDENCE_GAP_LIMIT, 128);
        assert!(EvidenceGapReason::WriterNotAccepting.is_writer_rejection());
        assert!(!EvidenceGapReason::WriterNotAccepting.is_database_gap());
        assert!(EvidenceGapReason::RetryExhausted.is_database_gap());
        assert!(!EvidenceGapReason::RetryExhausted.is_writer_rejection());
        assert!(!EvidenceGapReason::FreezeInvalid.is_database_gap());
        assert!(!EvidenceGapReason::FreezeInvalid.is_writer_rejection());
        assert_eq!(EvidenceWriterLifecycle::Open.as_str(), "OPEN");
        assert!(EvidenceWriterLifecycle::Open.accepting());
        assert!(!EvidenceWriterLifecycle::Failed.accepting());
    }
}
