use std::collections::BTreeMap;

use super::{ArtifactFailureCodeV4, ArtifactPartialReasonV4, ArtifactRuntimeErrorClass};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ArtifactRuntimeLifecycle {
    #[default]
    Starting,
    Open,
    Degraded,
    Draining,
    Closed,
}

impl ArtifactRuntimeLifecycle {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "STARTING",
            Self::Open => "OPEN",
            Self::Degraded => "DEGRADED",
            Self::Draining => "DRAINING",
            Self::Closed => "CLOSED",
        }
    }
}

/// Low-cardinality, process-local Artifact runtime state.
///
/// The snapshot intentionally cannot carry request ids, object keys, hashes,
/// payload bytes, or absolute paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ArtifactRuntimeSnapshot {
    pub(crate) lifecycle: ArtifactRuntimeLifecycle,
    pub(crate) accepting: bool,
    pub(crate) queue_capacity: usize,
    pub(crate) queue_depth: usize,
    pub(crate) queue_high_water: usize,
    pub(crate) max_buffered_plaintext_bytes: usize,
    pub(crate) buffered_plaintext_bytes: usize,
    pub(crate) buffered_plaintext_high_water: usize,
    pub(crate) buffered_s3_compressed_bytes: usize,
    pub(crate) buffered_s3_compressed_high_water: usize,
    pub(crate) in_flight: usize,
    pub(crate) in_flight_high_water: usize,
    pub(crate) active_stream_sessions: usize,
    pub(crate) active_stream_sessions_high_water: usize,
    pub(crate) queued_stream_batches: usize,
    pub(crate) queued_stream_batches_high_water: usize,
    pub(crate) buffered_stream_batch_bytes: usize,
    pub(crate) buffered_stream_batch_bytes_high_water: usize,
    pub(crate) success_total: u64,
    pub(crate) failure_total: u64,
    pub(crate) failures_by_reason: BTreeMap<ArtifactFailureCodeV4, u64>,
    pub(crate) backend_errors_by_class: BTreeMap<ArtifactRuntimeErrorClass, u64>,
    pub(crate) last_backend_error_class: Option<ArtifactRuntimeErrorClass>,
    pub(crate) disk_reserved_bytes: u64,
    pub(crate) disk_reserved_high_water: u64,
    pub(crate) stream_disk_reserved_bytes: u64,
    pub(crate) stream_disk_reserved_high_water: u64,
    pub(crate) stream_complete_total: u64,
    pub(crate) stream_partial_total: u64,
    pub(crate) stream_failed_total: u64,
    pub(crate) stream_partial_by_reason: BTreeMap<ArtifactPartialReasonV4, u64>,
    pub(crate) disk_free_bytes: Option<u64>,
    pub(crate) disk_free_threshold_bytes: u64,
    pub(crate) last_success_at: Option<i64>,
    pub(crate) last_error_at: Option<i64>,
    pub(crate) last_recovery_at: Option<i64>,
    pub(crate) reconcile_passes: u64,
    pub(crate) reconcile_cursor_generation: u64,
    pub(crate) reconcile_last_run_at: Option<i64>,
    pub(crate) reconcile_examined: u64,
    pub(crate) reconcile_deleted: u64,
    pub(crate) reconcile_missing: u64,
    pub(crate) reconcile_corrupt: u64,
    pub(crate) reconcile_errors: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ArtifactDrainReport {
    pub(crate) completed: bool,
    pub(crate) completed_count: usize,
    pub(crate) timed_out: bool,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
    pub(crate) gaps: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_snapshot_contains_only_low_cardinality_operational_fields() {
        let mut snapshot = ArtifactRuntimeSnapshot {
            lifecycle: ArtifactRuntimeLifecycle::Degraded,
            accepting: false,
            queue_capacity: 256,
            ..ArtifactRuntimeSnapshot::default()
        };
        snapshot
            .failures_by_reason
            .insert(ArtifactFailureCodeV4::DiskReserveExhausted, 2);
        snapshot
            .backend_errors_by_class
            .insert(ArtifactRuntimeErrorClass::Transport, 3);
        snapshot.last_backend_error_class = Some(ArtifactRuntimeErrorClass::Transport);

        let debug = format!("{snapshot:?}");
        assert!(debug.contains("DiskReserveExhausted"));
        assert!(debug.contains("Transport"));
        for forbidden in [
            "request_id",
            "object_key",
            "sha256",
            "local_root",
            "endpoint_url",
            "bucket",
            "key_prefix",
            "credential",
            "secret_access_key",
        ] {
            assert!(!debug.contains(forbidden));
        }
    }
}
