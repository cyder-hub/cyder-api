use std::collections::BTreeMap;

use super::RequestRecordId;

pub(crate) const RECENT_EVIDENCE_GAP_LIMIT: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SubmissionSequence(u64);

impl SubmissionSequence {
    pub(crate) const fn new(value: u64) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }

    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EvidenceGapReason {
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
    pub(crate) const ALL: [Self; 13] = [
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

    pub(crate) const fn as_str(self) -> &'static str {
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

    pub(crate) const fn is_writer_rejection(self) -> bool {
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

    pub(crate) const fn is_database_gap(self) -> bool {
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
pub(crate) enum EvidenceErrorCategory {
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

    pub(crate) const fn as_str(self) -> &'static str {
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
pub(crate) enum EvidenceSubmissionOutcome {
    Inserted,
    AlreadyPersisted,
    Conflict(EvidenceGapReason),
    Gap(EvidenceGapReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceGapSample {
    pub(crate) request_id: RequestRecordId,
    pub(crate) observed_at: i64,
    pub(crate) reason: EvidenceGapReason,
    pub(crate) attempt_count: u32,
    pub(crate) error_category: Option<EvidenceErrorCategory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum EvidenceWriterLifecycle {
    #[default]
    Open,
    Draining,
    Closed,
    Failed,
}

impl EvidenceWriterLifecycle {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Draining => "DRAINING",
            Self::Closed => "CLOSED",
            Self::Failed => "FAILED",
        }
    }

    pub(crate) const fn accepting(self) -> bool {
        matches!(self, Self::Open)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceFlushReport {
    pub(crate) target_sequence: SubmissionSequence,
    pub(crate) completed_sequence: Option<SubmissionSequence>,
    pub(crate) inserted: u64,
    pub(crate) already_persisted: u64,
    pub(crate) conflicts: u64,
    pub(crate) gaps: u64,
    pub(crate) retry_attempts: u64,
    pub(crate) notification_completed: u64,
    pub(crate) notification_deferred: u64,
    pub(crate) notification_failed: u64,
    pub(crate) admission_waiters_high_water: usize,
    pub(crate) elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceDrainReport {
    pub(crate) target_sequence: Option<SubmissionSequence>,
    pub(crate) completed_sequence: Option<SubmissionSequence>,
    pub(crate) inserted: u64,
    pub(crate) already_persisted: u64,
    pub(crate) conflicts: u64,
    pub(crate) gaps: u64,
    pub(crate) notification_completed: u64,
    pub(crate) notification_deferred: u64,
    pub(crate) notification_failed: u64,
    pub(crate) elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct EvidenceWriterSnapshot {
    pub(crate) lifecycle: EvidenceWriterLifecycle,
    pub(crate) queue_capacity: usize,
    pub(crate) queue_depth: usize,
    pub(crate) queue_high_water: usize,
    pub(crate) max_buffered_bytes: usize,
    pub(crate) buffered_bytes: usize,
    pub(crate) buffered_bytes_high_water: usize,
    pub(crate) admission_waiters: usize,
    pub(crate) admission_waiters_high_water: usize,
    pub(crate) in_flight: usize,
    pub(crate) in_flight_high_water: usize,
    pub(crate) enqueued: u64,
    pub(crate) inserted: u64,
    pub(crate) already_persisted: u64,
    pub(crate) conflicts: u64,
    pub(crate) retry_attempts: u64,
    pub(crate) retry_exhausted: u64,
    pub(crate) permanent_failures: u64,
    pub(crate) gap_total: u64,
    pub(crate) gaps_by_reason: BTreeMap<EvidenceGapReason, u64>,
    pub(crate) recent_gaps: Vec<EvidenceGapSample>,
    pub(crate) notification_pending: usize,
    pub(crate) notification_completed: u64,
    pub(crate) notification_deferred: u64,
    pub(crate) notification_failed: u64,
    pub(crate) finalizations_active: usize,
    pub(crate) finalizations_high_water: usize,
    pub(crate) worker_panics: u64,
    pub(crate) last_success_at: Option<i64>,
    pub(crate) last_error_at: Option<i64>,
    pub(crate) last_recovery_at: Option<i64>,
    pub(crate) last_flush_report: Option<EvidenceFlushReport>,
    pub(crate) last_drain_report: Option<EvidenceDrainReport>,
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
