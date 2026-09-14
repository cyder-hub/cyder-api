use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use chrono::Utc;
use tokio::sync::Semaphore;

#[cfg(test)]
use super::stream::ArtifactStreamOperationKind;
use super::{
    super::{
        ArtifactCaptureOutcomeV4, ArtifactFailureCodeV4, ArtifactInitialManifestV4,
        ArtifactObjectCapacity, ArtifactPartialReasonV4, ArtifactRuntimeErrorClass,
        ArtifactRuntimeLifecycle, ArtifactRuntimeSnapshot, ArtifactS3MemoryAccount,
    },
    admission::{ArtifactDiskReservation, ArtifactPlaintextReservation},
};
use crate::service::lifecycle::TaskReporter;
use {crate::config::RequestArtifactConfig, cyder_domain::request_evidence::RequestRecordId};

pub(super) struct ArtifactWriterShared {
    pub(super) item_capacity: Arc<Semaphore>,
    pub(super) max_buffered_plaintext_bytes: usize,
    pub(super) min_free_bytes: u64,
    pub(super) min_free_percent: u8,
    pub(super) root_has_unknown_entries: bool,
    task_reporter: Option<TaskReporter>,
    state: Mutex<ArtifactWriterRuntimeState>,
}

struct ArtifactWriterRuntimeState {
    lifecycle: ArtifactRuntimeLifecycle,
    accepting: bool,
    queue_capacity: usize,
    queue_depth: usize,
    queue_high_water: usize,
    buffered_plaintext_bytes: usize,
    buffered_plaintext_high_water: usize,
    buffered_s3_compressed_bytes: usize,
    buffered_s3_compressed_high_water: usize,
    in_flight: usize,
    in_flight_high_water: usize,
    active_stream_sessions: usize,
    active_stream_sessions_high_water: usize,
    queued_stream_batches: usize,
    queued_stream_batches_high_water: usize,
    buffered_stream_batch_bytes: usize,
    buffered_stream_batch_bytes_high_water: usize,
    owned_artifacts: HashMap<(RequestRecordId, super::super::ArtifactKindV4), usize>,
    success_total: u64,
    failure_total: u64,
    failures_by_reason: BTreeMap<ArtifactFailureCodeV4, u64>,
    backend_errors_by_class: BTreeMap<ArtifactRuntimeErrorClass, u64>,
    last_backend_error_class: Option<ArtifactRuntimeErrorClass>,
    disk_reserved_bytes: u64,
    disk_reserved_high_water: u64,
    stream_disk_reserved_bytes: u64,
    stream_disk_reserved_high_water: u64,
    stream_complete_total: u64,
    stream_partial_total: u64,
    stream_failed_total: u64,
    stream_partial_by_reason: BTreeMap<ArtifactPartialReasonV4, u64>,
    disk_free_threshold_bytes: u64,
    filesystem_capacity: Option<ArtifactObjectCapacity>,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
    observation_degraded: bool,
    reconcile_passes: u64,
    reconcile_cursor_generation: u64,
    reconcile_last_run_at: Option<i64>,
    reconcile_examined: u64,
    reconcile_deleted: u64,
    reconcile_missing: u64,
    reconcile_corrupt: u64,
    reconcile_errors: u64,
}

impl ArtifactWriterShared {
    pub(super) fn new(
        config: &RequestArtifactConfig,
        root_has_unknown_entries: bool,
        task_reporter: Option<TaskReporter>,
    ) -> Self {
        let (min_free_bytes, min_free_percent) = config.local_backend().map_or((1, 1), |local| {
            (local.min_free_bytes, local.min_free_percent)
        });
        Self {
            item_capacity: Arc::new(Semaphore::new(config.queue_capacity)),
            max_buffered_plaintext_bytes: config.max_buffered_plaintext_bytes,
            min_free_bytes,
            min_free_percent,
            root_has_unknown_entries,
            task_reporter,
            state: Mutex::new(ArtifactWriterRuntimeState {
                lifecycle: ArtifactRuntimeLifecycle::Starting,
                accepting: false,
                queue_capacity: config.queue_capacity,
                queue_depth: 0,
                queue_high_water: 0,
                buffered_plaintext_bytes: 0,
                buffered_plaintext_high_water: 0,
                buffered_s3_compressed_bytes: 0,
                buffered_s3_compressed_high_water: 0,
                in_flight: 0,
                in_flight_high_water: 0,
                active_stream_sessions: 0,
                active_stream_sessions_high_water: 0,
                queued_stream_batches: 0,
                queued_stream_batches_high_water: 0,
                buffered_stream_batch_bytes: 0,
                buffered_stream_batch_bytes_high_water: 0,
                owned_artifacts: HashMap::new(),
                success_total: 0,
                failure_total: 0,
                failures_by_reason: BTreeMap::new(),
                backend_errors_by_class: BTreeMap::new(),
                last_backend_error_class: None,
                disk_reserved_bytes: 0,
                disk_reserved_high_water: 0,
                stream_disk_reserved_bytes: 0,
                stream_disk_reserved_high_water: 0,
                stream_complete_total: 0,
                stream_partial_total: 0,
                stream_failed_total: 0,
                stream_partial_by_reason: BTreeMap::new(),
                disk_free_threshold_bytes: 0,
                filesystem_capacity: None,
                last_success_at: None,
                last_error_at: None,
                last_recovery_at: None,
                observation_degraded: root_has_unknown_entries,
                reconcile_passes: 0,
                reconcile_cursor_generation: 0,
                reconcile_last_run_at: None,
                reconcile_examined: 0,
                reconcile_deleted: 0,
                reconcile_missing: 0,
                reconcile_corrupt: 0,
                reconcile_errors: 0,
            }),
        }
    }

    pub(super) fn apply_probe(
        &self,
        result: Result<Option<ArtifactObjectCapacity>, CapacityProbeFailure>,
        initial: bool,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if matches!(
            state.lifecycle,
            ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
        ) {
            return;
        }
        match result {
            Ok(Some(capacity)) => {
                let Some(threshold) = free_threshold(
                    capacity.total_bytes,
                    self.min_free_bytes,
                    self.min_free_percent,
                ) else {
                    state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
                    state.accepting = false;
                    state.last_error_at = Some(now_millis());
                    return;
                };
                state.disk_free_threshold_bytes = threshold;
                state.filesystem_capacity = Some(capacity);
                state.accepting = capacity
                    .free_bytes
                    .checked_sub(state.disk_reserved_bytes)
                    .is_some_and(|remaining| remaining >= threshold);
                state.lifecycle = if state.accepting
                    && !self.root_has_unknown_entries
                    && !state.observation_degraded
                {
                    ArtifactRuntimeLifecycle::Open
                } else {
                    ArtifactRuntimeLifecycle::Degraded
                };
                if state.accepting && !initial {
                    state.last_recovery_at = Some(now_millis());
                }
            }
            Ok(None) => {
                state.disk_free_threshold_bytes = 0;
                state.filesystem_capacity = None;
                state.accepting = true;
                state.lifecycle = if !self.root_has_unknown_entries && !state.observation_degraded {
                    ArtifactRuntimeLifecycle::Open
                } else {
                    ArtifactRuntimeLifecycle::Degraded
                };
                if !initial {
                    state.last_recovery_at = Some(now_millis());
                }
            }
            Err(_) => {
                state.filesystem_capacity = None;
                state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
                state.accepting = false;
                state.last_error_at = Some(now_millis());
            }
        }
    }

    pub(super) fn is_accepting(&self) -> bool {
        self.state
            .lock()
            .expect("Artifact Writer state mutex poisoned")
            .accepting
    }

    pub(super) fn try_reserve_plaintext(
        self: &Arc<Self>,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV4> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV4::WriterUnavailable);
        }
        let buffered = state
            .buffered_plaintext_bytes
            .checked_add(plaintext_bytes)
            .ok_or(ArtifactFailureCodeV4::ByteCapacityExhausted)?;
        if buffered
            .checked_add(state.buffered_s3_compressed_bytes)
            .is_none_or(|combined| combined > self.max_buffered_plaintext_bytes)
        {
            return Err(ArtifactFailureCodeV4::ByteCapacityExhausted);
        }
        state.buffered_plaintext_bytes = buffered;
        state.buffered_plaintext_high_water = state.buffered_plaintext_high_water.max(buffered);
        Ok(ArtifactPlaintextReservation {
            shared: Some(Arc::clone(self)),
            plaintext_bytes,
        })
    }

    pub(super) fn try_reserve_disk(
        self: &Arc<Self>,
        disk_bytes: u64,
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV4> {
        self.try_reserve_disk_inner(disk_bytes, false)
    }

    pub(super) fn try_reserve_stream_disk(
        self: &Arc<Self>,
        disk_bytes: u64,
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV4> {
        self.try_reserve_disk_inner(disk_bytes, true)
    }

    pub(super) fn try_reserve_disk_inner(
        self: &Arc<Self>,
        disk_bytes: u64,
        stream: bool,
    ) -> Result<ArtifactDiskReservation, ArtifactFailureCodeV4> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV4::WriterUnavailable);
        }
        let Some(capacity) = state.filesystem_capacity else {
            return Ok(ArtifactDiskReservation {
                shared: Arc::clone(self),
                disk_bytes: 0,
                stream,
                bounded: false,
            });
        };
        let reserved = state
            .disk_reserved_bytes
            .checked_add(disk_bytes)
            .ok_or(ArtifactFailureCodeV4::DiskReserveExhausted)?;
        if capacity
            .free_bytes
            .checked_sub(reserved)
            .is_none_or(|remaining| remaining < state.disk_free_threshold_bytes)
        {
            return Err(ArtifactFailureCodeV4::DiskReserveExhausted);
        }
        state.disk_reserved_bytes = reserved;
        state.disk_reserved_high_water = state.disk_reserved_high_water.max(reserved);
        if stream {
            state.stream_disk_reserved_bytes = state
                .stream_disk_reserved_bytes
                .checked_add(disk_bytes)
                .ok_or(ArtifactFailureCodeV4::DiskReserveExhausted)?;
            state.stream_disk_reserved_high_water = state
                .stream_disk_reserved_high_water
                .max(state.stream_disk_reserved_bytes);
        }
        Ok(ArtifactDiskReservation {
            shared: Arc::clone(self),
            disk_bytes,
            stream,
            bounded: true,
        })
    }

    pub(super) fn try_grow_disk(
        &self,
        current_bytes: u64,
        target_bytes: u64,
        stream: bool,
    ) -> Result<(), ArtifactFailureCodeV4> {
        let growth = target_bytes
            .checked_sub(current_bytes)
            .ok_or(ArtifactFailureCodeV4::DiskReserveExhausted)?;
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !state.accepting {
            return Err(ArtifactFailureCodeV4::WriterUnavailable);
        }
        let reserved = state
            .disk_reserved_bytes
            .checked_add(growth)
            .ok_or(ArtifactFailureCodeV4::DiskReserveExhausted)?;
        let capacity = state
            .filesystem_capacity
            .ok_or(ArtifactFailureCodeV4::WriterUnavailable)?;
        if capacity
            .free_bytes
            .checked_sub(reserved)
            .is_none_or(|remaining| remaining < state.disk_free_threshold_bytes)
        {
            return Err(ArtifactFailureCodeV4::DiskReserveExhausted);
        }
        state.disk_reserved_bytes = reserved;
        state.disk_reserved_high_water = state.disk_reserved_high_water.max(reserved);
        if stream {
            state.stream_disk_reserved_bytes = state
                .stream_disk_reserved_bytes
                .checked_add(growth)
                .ok_or(ArtifactFailureCodeV4::DiskReserveExhausted)?;
            state.stream_disk_reserved_high_water = state
                .stream_disk_reserved_high_water
                .max(state.stream_disk_reserved_bytes);
        }
        Ok(())
    }

    pub(super) fn validate_worker_probe(
        &self,
        capacity: Option<ArtifactObjectCapacity>,
    ) -> Result<(), ArtifactFailureCodeV4> {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let Some(capacity) = capacity else {
            return Ok(());
        };
        let threshold = free_threshold(
            capacity.total_bytes,
            self.min_free_bytes,
            self.min_free_percent,
        )
        .ok_or(ArtifactFailureCodeV4::DiskReserveExhausted)?;
        state.filesystem_capacity = Some(capacity);
        state.disk_free_threshold_bytes = threshold;
        if capacity
            .free_bytes
            .checked_sub(state.disk_reserved_bytes)
            .is_none_or(|remaining| remaining < threshold)
        {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
            state.last_error_at = Some(now_millis());
            return Err(ArtifactFailureCodeV4::DiskReserveExhausted);
        }
        Ok(())
    }

    pub(super) fn release_plaintext(&self, plaintext_bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.buffered_plaintext_bytes = state
            .buffered_plaintext_bytes
            .checked_sub(plaintext_bytes)
            .expect("Artifact plaintext reservation underflow");
    }

    pub(super) fn release_disk(&self, disk_bytes: u64, stream: bool) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.disk_reserved_bytes = state
            .disk_reserved_bytes
            .checked_sub(disk_bytes)
            .expect("Artifact disk reservation underflow");
        if stream {
            state.stream_disk_reserved_bytes = state
                .stream_disk_reserved_bytes
                .checked_sub(disk_bytes)
                .expect("Artifact stream disk reservation underflow");
        }
    }

    pub(super) fn mark_stream_started(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.active_stream_sessions += 1;
        state.active_stream_sessions_high_water = state
            .active_stream_sessions_high_water
            .max(state.active_stream_sessions);
    }

    pub(super) fn release_stream_active(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.active_stream_sessions = state
            .active_stream_sessions
            .checked_sub(1)
            .expect("Artifact active stream session underflow");
    }

    pub(super) fn mark_stream_batch_queued(&self, batch_bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queued_stream_batches += 1;
        state.queued_stream_batches_high_water = state
            .queued_stream_batches_high_water
            .max(state.queued_stream_batches);
        state.buffered_stream_batch_bytes = state
            .buffered_stream_batch_bytes
            .checked_add(batch_bytes)
            .expect("Artifact buffered stream batch bytes overflow");
        state.buffered_stream_batch_bytes_high_water = state
            .buffered_stream_batch_bytes_high_water
            .max(state.buffered_stream_batch_bytes);
    }

    pub(super) fn release_stream_batch_queued(&self, batch_bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queued_stream_batches = state
            .queued_stream_batches
            .checked_sub(1)
            .expect("Artifact queued stream batch underflow");
        state.buffered_stream_batch_bytes = state
            .buffered_stream_batch_bytes
            .checked_sub(batch_bytes)
            .expect("Artifact buffered stream batch bytes underflow");
    }

    pub(super) fn record_stream_outcome(&self, manifest: &ArtifactInitialManifestV4) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let succeeded = match manifest.capture_outcome() {
            ArtifactCaptureOutcomeV4::Complete => {
                state.stream_complete_total = state.stream_complete_total.saturating_add(1);
                state.success_total = state.success_total.saturating_add(1);
                state.last_success_at = Some(now_millis());
                true
            }
            ArtifactCaptureOutcomeV4::Partial => {
                state.stream_partial_total = state.stream_partial_total.saturating_add(1);
                if let Some(reason) = manifest.partial_reason() {
                    let count = state.stream_partial_by_reason.entry(reason).or_default();
                    *count = count.saturating_add(1);
                }
                state.last_error_at = Some(now_millis());
                false
            }
            ArtifactCaptureOutcomeV4::Failed => {
                state.stream_failed_total = state.stream_failed_total.saturating_add(1);
                false
            }
        };
        drop(state);
        self.report_tick(succeeded);
    }

    pub(super) fn mark_queued(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queue_depth += 1;
        state.queue_high_water = state.queue_high_water.max(state.queue_depth);
    }

    pub(super) fn release_queue(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.queue_depth = state
            .queue_depth
            .checked_sub(1)
            .expect("Artifact queue reservation underflow");
    }

    pub(super) fn mark_in_flight(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.in_flight += 1;
        state.in_flight_high_water = state.in_flight_high_water.max(state.in_flight);
    }

    pub(super) fn release_in_flight(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.in_flight = state
            .in_flight
            .checked_sub(1)
            .expect("Artifact in-flight reservation underflow");
    }

    pub(super) fn mark_artifact_owned(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::super::ArtifactKindV4,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        *state
            .owned_artifacts
            .entry((request_id.clone(), artifact_kind))
            .or_default() += 1;
    }

    pub(super) fn release_artifact_owned(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::super::ArtifactKindV4,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let key = (request_id.clone(), artifact_kind);
        let count = state
            .owned_artifacts
            .get_mut(&key)
            .expect("Artifact ownership reservation underflow");
        *count = count
            .checked_sub(1)
            .expect("Artifact ownership reservation underflow");
        if *count == 0 {
            state.owned_artifacts.remove(&key);
        }
    }

    pub(super) fn owns_artifact(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: super::super::ArtifactKindV4,
    ) -> bool {
        self.state
            .lock()
            .expect("Artifact Writer state mutex poisoned")
            .owned_artifacts
            .contains_key(&(request_id.clone(), artifact_kind))
    }

    pub(super) fn record_success(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.success_total = state.success_total.saturating_add(1);
        state.last_success_at = Some(now_millis());
        drop(state);
        self.report_tick(true);
    }

    pub(super) fn record_failure(&self, code: ArtifactFailureCodeV4) {
        self.record_failure_inner(code, true);
    }

    pub(super) fn record_non_degrading_failure(&self, code: ArtifactFailureCodeV4) {
        self.record_failure_inner(code, false);
    }

    pub(super) fn record_failure_inner(&self, code: ArtifactFailureCodeV4, degrade_storage: bool) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.failure_total = state.failure_total.saturating_add(1);
        let count = state.failures_by_reason.entry(code).or_default();
        *count = count.saturating_add(1);
        state.last_error_at = Some(now_millis());
        if degrade_storage
            && is_storage_degrading_failure(code)
            && !matches!(
                state.lifecycle,
                ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
            )
        {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
        }
        drop(state);
        self.report_tick(false);
    }

    pub(super) fn mark_degraded(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !matches!(
            state.lifecycle,
            ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
        ) {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
            state.last_error_at = Some(now_millis());
        }
    }

    pub(super) fn mark_terminal_degraded(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if state.lifecycle != ArtifactRuntimeLifecycle::Closed {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
            state.last_error_at = Some(now_millis());
        }
    }

    pub(super) fn mark_observation_degraded(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if !matches!(
            state.lifecycle,
            ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
        ) {
            state.observation_degraded = true;
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.last_error_at = Some(now_millis());
        }
    }

    pub(super) fn record_reconcile_tick(&self, tick: ArtifactReconcileTick) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.reconcile_passes = state.reconcile_passes.saturating_add(1);
        state.reconcile_cursor_generation = tick.cursor_generation;
        state.reconcile_last_run_at = Some(tick.ran_at);
        state.reconcile_examined = state.reconcile_examined.saturating_add(tick.examined);
        state.reconcile_deleted = state.reconcile_deleted.saturating_add(tick.deleted);
        state.reconcile_missing = state.reconcile_missing.saturating_add(tick.missing);
        state.reconcile_corrupt = state.reconcile_corrupt.saturating_add(tick.corrupt);
        state.reconcile_errors = state.reconcile_errors.saturating_add(tick.errors);
    }

    pub(super) fn record_backend_error(&self, class: ArtifactRuntimeErrorClass) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        let count = state.backend_errors_by_class.entry(class).or_default();
        *count = count.saturating_add(1);
        state.last_backend_error_class = Some(class);
        state.last_error_at = Some(now_millis());
        if class.degrades_storage()
            && !matches!(
                state.lifecycle,
                ArtifactRuntimeLifecycle::Draining | ArtifactRuntimeLifecycle::Closed
            )
        {
            state.lifecycle = ArtifactRuntimeLifecycle::Degraded;
            state.accepting = false;
        }
    }

    pub(super) fn begin_draining(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        if state.lifecycle != ArtifactRuntimeLifecycle::Closed {
            state.lifecycle = ArtifactRuntimeLifecycle::Draining;
            state.accepting = false;
        }
    }

    pub(super) fn mark_closed(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.lifecycle = ArtifactRuntimeLifecycle::Closed;
        state.accepting = false;
    }

    pub(super) fn snapshot(&self) -> ArtifactRuntimeSnapshot {
        let state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        ArtifactRuntimeSnapshot {
            lifecycle: state.lifecycle,
            accepting: state.accepting,
            queue_capacity: state.queue_capacity,
            queue_depth: state.queue_depth,
            queue_high_water: state.queue_high_water,
            max_buffered_plaintext_bytes: self.max_buffered_plaintext_bytes,
            buffered_plaintext_bytes: state.buffered_plaintext_bytes,
            buffered_plaintext_high_water: state.buffered_plaintext_high_water,
            buffered_s3_compressed_bytes: state.buffered_s3_compressed_bytes,
            buffered_s3_compressed_high_water: state.buffered_s3_compressed_high_water,
            in_flight: state.in_flight,
            in_flight_high_water: state.in_flight_high_water,
            active_stream_sessions: state.active_stream_sessions,
            active_stream_sessions_high_water: state.active_stream_sessions_high_water,
            queued_stream_batches: state.queued_stream_batches,
            queued_stream_batches_high_water: state.queued_stream_batches_high_water,
            buffered_stream_batch_bytes: state.buffered_stream_batch_bytes,
            buffered_stream_batch_bytes_high_water: state.buffered_stream_batch_bytes_high_water,
            success_total: state.success_total,
            failure_total: state.failure_total,
            failures_by_reason: state.failures_by_reason.clone(),
            backend_errors_by_class: state.backend_errors_by_class.clone(),
            last_backend_error_class: state.last_backend_error_class,
            disk_reserved_bytes: state.disk_reserved_bytes,
            disk_reserved_high_water: state.disk_reserved_high_water,
            stream_disk_reserved_bytes: state.stream_disk_reserved_bytes,
            stream_disk_reserved_high_water: state.stream_disk_reserved_high_water,
            stream_complete_total: state.stream_complete_total,
            stream_partial_total: state.stream_partial_total,
            stream_failed_total: state.stream_failed_total,
            stream_partial_by_reason: state.stream_partial_by_reason.clone(),
            disk_free_bytes: state
                .filesystem_capacity
                .map(|capacity| capacity.free_bytes),
            disk_free_threshold_bytes: state.disk_free_threshold_bytes,
            last_success_at: state.last_success_at,
            last_error_at: state.last_error_at,
            last_recovery_at: state.last_recovery_at,
            reconcile_passes: state.reconcile_passes,
            reconcile_cursor_generation: state.reconcile_cursor_generation,
            reconcile_last_run_at: state.reconcile_last_run_at,
            reconcile_examined: state.reconcile_examined,
            reconcile_deleted: state.reconcile_deleted,
            reconcile_missing: state.reconcile_missing,
            reconcile_corrupt: state.reconcile_corrupt,
            reconcile_errors: state.reconcile_errors,
        }
    }

    fn report_tick(&self, succeeded: bool) {
        if let Some(reporter) = self.task_reporter.as_ref() {
            if succeeded {
                reporter.tick_succeeded();
            } else {
                reporter.tick_failed();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn set_capacity_for_test(&self, capacity: ArtifactObjectCapacity) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.filesystem_capacity = Some(capacity);
        state.disk_free_threshold_bytes = free_threshold(
            capacity.total_bytes,
            self.min_free_bytes,
            self.min_free_percent,
        )
        .unwrap();
        state.lifecycle = ArtifactRuntimeLifecycle::Open;
        state.accepting = true;
    }
}

impl ArtifactS3MemoryAccount for ArtifactWriterShared {
    fn try_reserve(&self, bytes: usize) -> bool {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        // This account is handed only to an already-admitted S3 write.  Drain
        // closes capture admission, but admitted compression/multipart work
        // must retain bounded access to its shared memory budget until it
        // completes or is force-cancelled.
        let Some(compressed) = state.buffered_s3_compressed_bytes.checked_add(bytes) else {
            return false;
        };
        if state
            .buffered_plaintext_bytes
            .checked_add(compressed)
            .is_none_or(|combined| combined > self.max_buffered_plaintext_bytes)
        {
            return false;
        }
        state.buffered_s3_compressed_bytes = compressed;
        state.buffered_s3_compressed_high_water =
            state.buffered_s3_compressed_high_water.max(compressed);
        true
    }

    fn release(&self, bytes: usize) {
        let mut state = self
            .state
            .lock()
            .expect("Artifact Writer state mutex poisoned");
        state.buffered_s3_compressed_bytes = state
            .buffered_s3_compressed_bytes
            .checked_sub(bytes)
            .expect("Artifact S3 compressed-byte reservation underflow");
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ArtifactReconcileTick {
    pub(crate) ran_at: i64,
    pub(crate) cursor_generation: u64,
    pub(crate) examined: u64,
    pub(crate) deleted: u64,
    pub(crate) missing: u64,
    pub(crate) corrupt: u64,
    pub(crate) errors: u64,
}

fn is_storage_degrading_failure(code: ArtifactFailureCodeV4) -> bool {
    matches!(
        code,
        ArtifactFailureCodeV4::DiskReserveExhausted
            | ArtifactFailureCodeV4::WriterUnavailable
            | ArtifactFailureCodeV4::CompressionFailed
            | ArtifactFailureCodeV4::ObjectWriteFailed
            | ArtifactFailureCodeV4::ObjectFinalizeFailed
            | ArtifactFailureCodeV4::ObjectConflict
            | ArtifactFailureCodeV4::CompletionTimeout
    )
}

pub(super) fn free_threshold(
    total_bytes: u64,
    min_free_bytes: u64,
    min_free_percent: u8,
) -> Option<u64> {
    let percent = total_bytes
        .checked_mul(u64::from(min_free_percent))?
        .checked_add(99)?
        / 100;
    Some(min_free_bytes.max(percent))
}

pub(crate) fn gzip_worst_case_reservation(plaintext_bytes: usize) -> Option<u64> {
    let source = u64::try_from(plaintext_bytes).ok()?;
    source
        .checked_add(source >> 12)?
        .checked_add(source >> 14)?
        .checked_add(source >> 25)?
        .checked_add(32)
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug)]
pub(super) enum CapacityProbeFailure {
    Unavailable,
    Storage,
    Panicked,
}

#[cfg(test)]
pub(super) trait ArtifactWorkerHook: Send + Sync {
    fn before_execute(&self);

    fn stream_failure(
        &self,
        _operation: ArtifactStreamOperationKind,
    ) -> Option<ArtifactFailureCodeV4> {
        None
    }
}

#[cfg(test)]
pub(super) struct NoopArtifactWorkerHook;

#[cfg(test)]
impl ArtifactWorkerHook for NoopArtifactWorkerHook {
    fn before_execute(&self) {}
}
