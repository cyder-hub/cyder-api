use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures::FutureExt;
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::{
    config::EvidenceWriterConfig,
    database::{
        credit_account::CreditAccountSnapshot,
        request_record::{
            EvidenceConflictKind, EvidencePersistenceError, PersistOutcome, RequestRecordRepository,
        },
        runtime::{DatabaseBackendKind, DatabaseRuntime},
    },
    service::runtime::credit::CreditRuntimeLease,
};

use super::{
    EvidenceEnvelopeV11, EvidenceErrorCategory, EvidenceGapReason, EvidenceGapSample,
    EvidenceSubmissionOutcome, EvidenceWriterLifecycle, EvidenceWriterSnapshot,
    RECENT_EVIDENCE_GAP_LIMIT, RequestRecordId, SubmissionSequence,
};

#[cfg(test)]
use super::{EvidenceEnvelopeValidationError, RequestRecord};

#[async_trait::async_trait]
pub(crate) trait RequestRecordPersistedSink: Send + Sync {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestRecordPersistedSinkError {
    IngestFailed,
}

pub(crate) struct RequestRecordPersistedSinkFanout {
    sinks: Vec<Arc<dyn RequestRecordPersistedSink>>,
}

impl RequestRecordPersistedSinkFanout {
    pub(crate) fn new(sinks: Vec<Arc<dyn RequestRecordPersistedSink>>) -> Self {
        Self { sinks }
    }
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for RequestRecordPersistedSinkFanout {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        let mut result = Ok(());
        for (sink_index, sink) in self.sinks.iter().enumerate() {
            match AssertUnwindSafe(sink.on_request_record_persisted(context.clone()))
                .catch_unwind()
                .await
            {
                Ok(Ok(())) => {}
                Ok(Err(RequestRecordPersistedSinkError::IngestFailed)) => {
                    result = Err(RequestRecordPersistedSinkError::IngestFailed);
                }
                Err(_) => {
                    crate::error_event!(
                        "request_evidence.persisted_sink_fanout_panicked",
                        sink_index = sink_index,
                    );
                    result = Err(RequestRecordPersistedSinkError::IngestFailed);
                }
            }
        }
        result
    }
}

#[cfg(test)]
pub(crate) struct TestRequestRecordPersistedSinkHub {
    primary: Arc<dyn RequestRecordPersistedSink>,
    observer: std::sync::RwLock<Option<Arc<dyn RequestRecordPersistedSink>>>,
}

#[cfg(test)]
impl TestRequestRecordPersistedSinkHub {
    pub(crate) fn new(primary: Arc<dyn RequestRecordPersistedSink>) -> Self {
        Self {
            primary,
            observer: std::sync::RwLock::new(None),
        }
    }

    pub(crate) fn install_observer(&self, observer: Arc<dyn RequestRecordPersistedSink>) {
        *self
            .observer
            .write()
            .expect("test persisted sink observer lock poisoned") = Some(observer);
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl RequestRecordPersistedSink for TestRequestRecordPersistedSinkHub {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        let primary_result = self
            .primary
            .on_request_record_persisted(context.clone())
            .await;
        let observer = self
            .observer
            .read()
            .expect("test persisted sink observer lock poisoned")
            .clone();
        let observer_result = match observer {
            Some(observer) => observer.on_request_record_persisted(context).await,
            None => Ok(()),
        };
        primary_result.and(observer_result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordPersistedContext {
    pub(crate) request_record_id: i64,
    pub(crate) request_id: String,
    pub(crate) api_key_id: i64,
    pub(crate) completed_at: i64,
    pub(crate) credit_account: Option<CreditAccountSnapshot>,
    #[cfg(test)]
    pub(crate) final_error_stage: Option<crate::schema::enum_def::ExecutionStage>,
    #[cfg(test)]
    pub(crate) response_visibility: crate::schema::enum_def::ResponseVisibility,
}

#[async_trait::async_trait]
trait EvidencePersister: Send + Sync {
    async fn persist(
        &self,
        envelope: &EvidenceEnvelopeV11,
    ) -> Result<PersistOutcome, EvidencePersistenceError>;
}

struct RepositoryEvidencePersister {
    database: Arc<DatabaseRuntime>,
}

#[async_trait::async_trait]
impl EvidencePersister for RepositoryEvidencePersister {
    async fn persist(
        &self,
        envelope: &EvidenceEnvelopeV11,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        RequestRecordRepository::persist_envelope(self.database.as_ref(), envelope).await
    }
}

#[async_trait::async_trait]
trait RetrySleeper: Send + Sync {
    async fn sleep(&self, delay: Duration);
}

struct TokioRetrySleeper;

#[async_trait::async_trait]
impl RetrySleeper for TokioRetrySleeper {
    async fn sleep(&self, delay: Duration) {
        tokio::time::sleep(delay).await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidenceAdmissionResult {
    Accepted(SubmissionSequence),
    Gap {
        sequence: SubmissionSequence,
        reason: EvidenceGapReason,
    },
}

pub(crate) struct EvidenceSubmission {
    sequence: SubmissionSequence,
    envelope: EvidenceEnvelopeV11,
}

impl EvidenceSubmission {
    pub(crate) fn new(sequence: SubmissionSequence, envelope: EvidenceEnvelopeV11) -> Self {
        Self { sequence, envelope }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct BarrierTotals {
    inserted: u64,
    already_persisted: u64,
    conflicts: u64,
    gaps: u64,
    retry_attempts: u64,
    notification_completed: u64,
    notification_deferred: u64,
    notification_failed: u64,
}

struct FlushBarrierState {
    totals: BarrierTotals,
    waiters: Vec<oneshot::Sender<BarrierSnapshot>>,
}

#[derive(Debug, Clone, Copy)]
struct BarrierSnapshot {
    completed_sequence: SubmissionSequence,
    totals: BarrierTotals,
    admission_waiters_high_water: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotificationOutcome {
    Completed,
    Deferred,
    Failed,
}

impl EvidenceAdmissionResult {
    #[cfg(test)]
    pub(crate) const fn accepted(self) -> bool {
        matches!(self, Self::Accepted(_))
    }
}

struct WriterRuntimeState {
    lifecycle: EvidenceWriterLifecycle,
    drain_started: bool,
    last_assigned_sequence: u64,
    completed_sequence: u64,
    completed_ranges: BTreeMap<u64, u64>,
    flush_barriers: BTreeMap<u64, FlushBarrierState>,
    queue_depth: usize,
    queue_high_water: usize,
    buffered_bytes: usize,
    buffered_bytes_high_water: usize,
    admission_waiters: usize,
    admission_waiters_high_water: usize,
    in_flight: usize,
    in_flight_high_water: usize,
    enqueued: u64,
    inserted: u64,
    already_persisted: u64,
    conflicts: u64,
    retry_attempts: u64,
    retry_exhausted: u64,
    permanent_failures: u64,
    gap_total: u64,
    gaps_by_reason: BTreeMap<EvidenceGapReason, u64>,
    recent_gaps: VecDeque<EvidenceGapSample>,
    worker_panics: u64,
    notification_pending: usize,
    notification_completed: u64,
    notification_deferred: u64,
    notification_failed: u64,
    finalizations_active: usize,
    finalizations_high_water: usize,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
    last_flush_report: Option<super::EvidenceFlushReport>,
    last_drain_report: Option<super::EvidenceDrainReport>,
}

const EVIDENCE_FAILURE_LOG_WINDOW_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureLogDecision {
    Emit { occurrences: u64 },
    Suppress,
}

#[derive(Debug)]
struct FailureLogWindow {
    started_at: i64,
    suppressed: u64,
}

impl FailureLogWindow {
    fn observe(&mut self, now: i64) -> FailureLogDecision {
        if now.saturating_sub(self.started_at) >= EVIDENCE_FAILURE_LOG_WINDOW_MS {
            let occurrences = self.suppressed.saturating_add(1);
            self.started_at = now;
            self.suppressed = 0;
            FailureLogDecision::Emit { occurrences }
        } else {
            self.suppressed = self.suppressed.saturating_add(1);
            FailureLogDecision::Suppress
        }
    }
}

#[derive(Default)]
struct EvidenceLogThrottle {
    gaps: BTreeMap<EvidenceGapReason, FailureLogWindow>,
    persistence: BTreeMap<EvidenceErrorCategory, FailureLogWindow>,
}

impl EvidenceLogThrottle {
    fn observe_gap(&mut self, reason: EvidenceGapReason, now: i64) -> FailureLogDecision {
        match self.gaps.get_mut(&reason) {
            Some(window) => window.observe(now),
            None => {
                self.gaps.insert(
                    reason,
                    FailureLogWindow {
                        started_at: now,
                        suppressed: 0,
                    },
                );
                FailureLogDecision::Emit { occurrences: 1 }
            }
        }
    }

    fn observe_persistence_failure(
        &mut self,
        category: EvidenceErrorCategory,
        now: i64,
    ) -> FailureLogDecision {
        match self.persistence.get_mut(&category) {
            Some(window) => window.observe(now),
            None => {
                self.persistence.insert(
                    category,
                    FailureLogWindow {
                        started_at: now,
                        suppressed: 0,
                    },
                );
                FailureLogDecision::Emit { occurrences: 1 }
            }
        }
    }

    fn observe_persistence_recovery(&mut self, category: EvidenceErrorCategory) -> Option<u64> {
        self.persistence
            .remove(&category)
            .map(|window| window.suppressed)
    }
}

impl Default for WriterRuntimeState {
    fn default() -> Self {
        Self {
            lifecycle: EvidenceWriterLifecycle::Open,
            drain_started: false,
            last_assigned_sequence: 0,
            completed_sequence: 0,
            completed_ranges: BTreeMap::new(),
            flush_barriers: BTreeMap::new(),
            queue_depth: 0,
            queue_high_water: 0,
            buffered_bytes: 0,
            buffered_bytes_high_water: 0,
            admission_waiters: 0,
            admission_waiters_high_water: 0,
            in_flight: 0,
            in_flight_high_water: 0,
            enqueued: 0,
            inserted: 0,
            already_persisted: 0,
            conflicts: 0,
            retry_attempts: 0,
            retry_exhausted: 0,
            permanent_failures: 0,
            gap_total: 0,
            gaps_by_reason: BTreeMap::new(),
            recent_gaps: VecDeque::with_capacity(RECENT_EVIDENCE_GAP_LIMIT),
            worker_panics: 0,
            notification_pending: 0,
            notification_completed: 0,
            notification_deferred: 0,
            notification_failed: 0,
            finalizations_active: 0,
            finalizations_high_water: 0,
            last_success_at: None,
            last_error_at: None,
            last_recovery_at: None,
            last_flush_report: None,
            last_drain_report: None,
        }
    }
}

struct WriterShared {
    config: EvidenceWriterConfig,
    state: Mutex<WriterRuntimeState>,
    log_throttle: Mutex<EvidenceLogThrottle>,
    changed: tokio::sync::Notify,
}

impl WriterShared {
    fn next_sequence(&self) -> SubmissionSequence {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.last_assigned_sequence = state
            .last_assigned_sequence
            .checked_add(1)
            .expect("evidence submission sequence exhausted");
        SubmissionSequence::new(state.last_assigned_sequence)
            .expect("evidence submission sequence must remain non-zero")
    }

    fn register_flush_barrier(
        &self,
    ) -> Option<(SubmissionSequence, oneshot::Receiver<BarrierSnapshot>)> {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        let barrier = Self::register_barrier_locked(&mut state);
        drop(state);
        self.changed.notify_waiters();
        barrier
    }

    fn register_barrier_locked(
        state: &mut WriterRuntimeState,
    ) -> Option<(SubmissionSequence, oneshot::Receiver<BarrierSnapshot>)> {
        let target = SubmissionSequence::new(state.last_assigned_sequence)?;
        let (sender, receiver) = oneshot::channel();
        if state.completed_sequence >= target.get() {
            let _ = sender.send(BarrierSnapshot {
                completed_sequence: target,
                totals: Self::barrier_totals(&state),
                admission_waiters_high_water: state.admission_waiters_high_water,
            });
        } else if let Some(barrier) = state.flush_barriers.get_mut(&target.get()) {
            barrier.waiters.push(sender);
        } else {
            let totals = Self::barrier_totals(&state);
            state.flush_barriers.insert(
                target.get(),
                FlushBarrierState {
                    totals,
                    waiters: vec![sender],
                },
            );
        }
        Some((target, receiver))
    }

    fn begin_drain(
        &self,
    ) -> (
        bool,
        Option<(SubmissionSequence, oneshot::Receiver<BarrierSnapshot>)>,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if state.drain_started {
            return (false, None);
        }
        state.drain_started = true;
        if state.lifecycle == EvidenceWriterLifecycle::Open {
            state.lifecycle = EvidenceWriterLifecycle::Draining;
        }
        let barrier = Self::register_barrier_locked(&mut state);
        drop(state);
        self.changed.notify_waiters();
        (true, barrier)
    }

    fn barrier_totals(state: &WriterRuntimeState) -> BarrierTotals {
        BarrierTotals {
            inserted: state.inserted,
            already_persisted: state.already_persisted,
            conflicts: state.conflicts,
            gaps: state.gap_total,
            retry_attempts: state.retry_attempts,
            notification_completed: state.notification_completed,
            notification_deferred: state.notification_deferred,
            notification_failed: state.notification_failed,
        }
    }

    fn update_barriers(
        state: &mut WriterRuntimeState,
        sequence: SubmissionSequence,
        update: impl Fn(&mut BarrierTotals),
    ) {
        for (_, barrier) in state.flush_barriers.range_mut(sequence.get()..) {
            update(&mut barrier.totals);
        }
    }

    fn mark_sequence_completed(&self, sequence: SubmissionSequence) {
        let mut ready = Vec::new();
        {
            let mut state = self
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            let value = sequence.get();
            if value <= state.completed_sequence
                || state
                    .completed_ranges
                    .range(..=value)
                    .next_back()
                    .is_some_and(|(_, end)| value <= *end)
            {
                crate::error_event!(
                    "persistence.request_record_sequence_completed_twice",
                    sequence = value,
                );
                return;
            }

            let mut start = value;
            let mut end = value;
            if let Some((previous_start, previous_end)) = state
                .completed_ranges
                .range(..value)
                .next_back()
                .map(|(start, end)| (*start, *end))
                && previous_end.checked_add(1) == Some(value)
            {
                state.completed_ranges.remove(&previous_start);
                start = previous_start;
            }
            if let Some(next_start) = value.checked_add(1)
                && let Some(next_end) = state.completed_ranges.remove(&next_start)
            {
                end = next_end;
            }
            state.completed_ranges.insert(start, end);

            while let Some(next_start) = state.completed_sequence.checked_add(1) {
                let Some(next_end) = state.completed_ranges.remove(&next_start) else {
                    break;
                };
                state.completed_sequence = next_end;
            }

            let completed = state.completed_sequence;
            let ready_targets = state
                .flush_barriers
                .range(..=completed)
                .map(|(target, _)| *target)
                .collect::<Vec<_>>();
            for target in ready_targets {
                if let Some(barrier) = state.flush_barriers.remove(&target) {
                    let snapshot = BarrierSnapshot {
                        completed_sequence: SubmissionSequence::new(target)
                            .expect("flush barrier target should be non-zero"),
                        totals: barrier.totals,
                        admission_waiters_high_water: state.admission_waiters_high_water,
                    };
                    ready.push((barrier.waiters, snapshot));
                }
            }
        }
        for (waiters, snapshot) in ready {
            for waiter in waiters {
                let _ = waiter.send(snapshot);
            }
        }
        self.changed.notify_waiters();
    }

    fn set_last_flush_report(&self, report: super::EvidenceFlushReport) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if state
            .last_flush_report
            .as_ref()
            .is_none_or(|current| current.target_sequence <= report.target_sequence)
        {
            state.last_flush_report = Some(report);
        }
    }

    fn set_last_drain_report(&self, report: super::EvidenceDrainReport) {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .last_drain_report = Some(report);
        self.changed.notify_waiters();
    }

    fn snapshot(&self) -> EvidenceWriterSnapshot {
        let state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        EvidenceWriterSnapshot {
            lifecycle: state.lifecycle,
            queue_capacity: self.config.queue_capacity,
            queue_depth: state.queue_depth,
            queue_high_water: state.queue_high_water,
            max_buffered_bytes: self.config.max_buffered_bytes,
            buffered_bytes: state.buffered_bytes,
            buffered_bytes_high_water: state.buffered_bytes_high_water,
            admission_waiters: state.admission_waiters,
            admission_waiters_high_water: state.admission_waiters_high_water,
            in_flight: state.in_flight,
            in_flight_high_water: state.in_flight_high_water,
            enqueued: state.enqueued,
            inserted: state.inserted,
            already_persisted: state.already_persisted,
            conflicts: state.conflicts,
            retry_attempts: state.retry_attempts,
            retry_exhausted: state.retry_exhausted,
            permanent_failures: state.permanent_failures,
            gap_total: state.gap_total,
            gaps_by_reason: state.gaps_by_reason.clone(),
            recent_gaps: state.recent_gaps.iter().cloned().collect(),
            notification_pending: state.notification_pending,
            notification_completed: state.notification_completed,
            notification_deferred: state.notification_deferred,
            notification_failed: state.notification_failed,
            finalizations_active: state.finalizations_active,
            finalizations_high_water: state.finalizations_high_water,
            worker_panics: state.worker_panics,
            last_success_at: state.last_success_at,
            last_error_at: state.last_error_at,
            last_recovery_at: state.last_recovery_at,
            last_flush_report: state.last_flush_report.clone(),
            last_drain_report: state.last_drain_report.clone(),
        }
    }

    fn lifecycle(&self) -> EvidenceWriterLifecycle {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .lifecycle
    }

    fn transition_to_closed(&self) {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .lifecycle = EvidenceWriterLifecycle::Closed;
        self.changed.notify_waiters();
    }

    fn transition_to_failed(&self) {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .lifecycle = EvidenceWriterLifecycle::Failed;
        self.changed.notify_waiters();
    }

    fn mark_finalization_started(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.finalizations_active = state.finalizations_active.saturating_add(1);
        state.finalizations_high_water = state
            .finalizations_high_water
            .max(state.finalizations_active);
        drop(state);
        self.changed.notify_waiters();
    }

    fn mark_finalization_completed(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.finalizations_active = state.finalizations_active.saturating_sub(1);
        drop(state);
        self.changed.notify_waiters();
    }

    fn finalizations_active(&self) -> usize {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .finalizations_active
    }

    fn reserve_bytes(self: &Arc<Self>, bytes: usize) -> Result<ByteReservation, EvidenceGapReason> {
        if bytes > self.config.max_buffered_bytes {
            return Err(EvidenceGapReason::EnvelopeExceedsBufferBudget);
        }
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if state.lifecycle != EvidenceWriterLifecycle::Open {
            return Err(EvidenceGapReason::WriterNotAccepting);
        }
        let Some(next) = state.buffered_bytes.checked_add(bytes) else {
            return Err(EvidenceGapReason::BufferBudgetExhausted);
        };
        if next > self.config.max_buffered_bytes {
            return Err(EvidenceGapReason::BufferBudgetExhausted);
        }
        state.buffered_bytes = next;
        state.buffered_bytes_high_water = state.buffered_bytes_high_water.max(next);
        drop(state);
        self.changed.notify_waiters();
        Ok(ByteReservation {
            shared: Arc::clone(self),
            bytes,
        })
    }

    fn mark_waiter_started(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.admission_waiters += 1;
        state.admission_waiters_high_water = state
            .admission_waiters_high_water
            .max(state.admission_waiters);
        drop(state);
        self.changed.notify_waiters();
    }

    fn mark_waiter_finished(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.admission_waiters = state.admission_waiters.saturating_sub(1);
        drop(state);
        self.changed.notify_waiters();
    }

    fn mark_enqueued(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.queue_depth += 1;
        state.queue_high_water = state.queue_high_water.max(state.queue_depth);
        state.enqueued = state.enqueued.saturating_add(1);
        drop(state);
        self.changed.notify_waiters();
    }

    fn mark_in_flight(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.queue_depth = state.queue_depth.saturating_sub(1);
        state.in_flight += 1;
        state.in_flight_high_water = state.in_flight_high_water.max(state.in_flight);
        drop(state);
        self.changed.notify_waiters();
    }

    fn complete(
        &self,
        phase: SubmissionPhase,
        sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        outcome: EvidenceSubmissionOutcome,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
    ) {
        let now = now_ms();
        let mut gap_reason = None;
        let mut completes_sequence = true;
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        match phase {
            SubmissionPhase::Queued => {
                state.queue_depth = state.queue_depth.saturating_sub(1);
            }
            SubmissionPhase::InFlight => {
                state.in_flight = state.in_flight.saturating_sub(1);
            }
        }
        match outcome {
            EvidenceSubmissionOutcome::Inserted => {
                state.inserted = state.inserted.saturating_add(1);
                state.last_success_at = Some(now);
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.inserted = totals.inserted.saturating_add(1);
                });
                completes_sequence = false;
            }
            EvidenceSubmissionOutcome::AlreadyPersisted => {
                state.already_persisted = state.already_persisted.saturating_add(1);
                state.last_success_at = Some(now);
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.already_persisted = totals.already_persisted.saturating_add(1);
                });
            }
            EvidenceSubmissionOutcome::Conflict(reason) => {
                state.conflicts = state.conflicts.saturating_add(1);
                state.last_error_at = Some(now);
                Self::push_gap(
                    &mut state,
                    sequence,
                    request_id,
                    reason,
                    attempt_count,
                    error_category,
                    now,
                );
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.conflicts = totals.conflicts.saturating_add(1);
                    totals.gaps = totals.gaps.saturating_add(1);
                });
                gap_reason = Some(reason);
            }
            EvidenceSubmissionOutcome::Gap(reason) => {
                state.last_error_at = Some(now);
                Self::push_gap(
                    &mut state,
                    sequence,
                    request_id,
                    reason,
                    attempt_count,
                    error_category,
                    now,
                );
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.gaps = totals.gaps.saturating_add(1);
                });
                gap_reason = Some(reason);
            }
        }
        drop(state);
        if let Some(reason) = gap_reason {
            self.log_gap(reason, now);
        }
        if completes_sequence {
            self.mark_sequence_completed(sequence);
        }
        self.changed.notify_waiters();
    }

    fn record_gap(
        &self,
        sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        reason: EvidenceGapReason,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
    ) {
        let now = now_ms();
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.last_error_at = Some(now);
        Self::push_gap(
            &mut state,
            sequence,
            request_id,
            reason,
            attempt_count,
            error_category,
            now,
        );
        Self::update_barriers(&mut state, sequence, |totals| {
            totals.gaps = totals.gaps.saturating_add(1);
        });
        drop(state);
        self.log_gap(reason, now);
        self.mark_sequence_completed(sequence);
        self.changed.notify_waiters();
    }

    fn record_retry_scheduled(
        &self,
        sequence: SubmissionSequence,
        category: EvidenceErrorCategory,
        failed_attempt: u32,
        delay: Duration,
    ) {
        let now = now_ms();
        {
            let mut state = self
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            state.retry_attempts = state.retry_attempts.saturating_add(1);
            state.last_error_at = Some(now);
            Self::update_barriers(&mut state, sequence, |totals| {
                totals.retry_attempts = totals.retry_attempts.saturating_add(1);
            });
        }
        crate::debug_event!(
            "persistence.request_record_retry_scheduled",
            category = category.as_str(),
            failed_attempt = failed_attempt,
            delay_ms = delay.as_millis(),
        );
        let decision = self
            .log_throttle
            .lock()
            .expect("evidence writer log throttle lock poisoned")
            .observe_persistence_failure(category, now);
        if let FailureLogDecision::Emit { occurrences } = decision {
            crate::warn_event!(
                "persistence.request_record_degraded",
                category = category.as_str(),
                occurrences = occurrences,
            );
        }
        self.changed.notify_waiters();
    }

    fn record_persistence_terminal_failure(&self, transient: bool) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if transient {
            state.retry_exhausted = state.retry_exhausted.saturating_add(1);
        } else {
            state.permanent_failures = state.permanent_failures.saturating_add(1);
        }
    }

    fn record_recovery(&self, category: EvidenceErrorCategory, attempt_count: u32) {
        let now = now_ms();
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .last_recovery_at = Some(now);
        if let Some(suppressed) = self
            .log_throttle
            .lock()
            .expect("evidence writer log throttle lock poisoned")
            .observe_persistence_recovery(category)
        {
            crate::info_event!(
                "persistence.request_evidence_recovered",
                category = category.as_str(),
                attempt_count = attempt_count,
                suppressed = suppressed,
            );
        }
        self.changed.notify_waiters();
    }

    fn mark_notification_pending(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.notification_pending = state.notification_pending.saturating_add(1);
        drop(state);
        self.changed.notify_waiters();
    }

    fn complete_notification(
        &self,
        sequence: SubmissionSequence,
        outcome: NotificationOutcome,
        was_pending: bool,
    ) {
        {
            let mut state = self
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            if was_pending {
                state.notification_pending = state.notification_pending.saturating_sub(1);
            }
            match outcome {
                NotificationOutcome::Completed => {
                    state.notification_completed = state.notification_completed.saturating_add(1);
                    Self::update_barriers(&mut state, sequence, |totals| {
                        totals.notification_completed =
                            totals.notification_completed.saturating_add(1);
                    });
                }
                NotificationOutcome::Deferred => {
                    state.notification_deferred = state.notification_deferred.saturating_add(1);
                    Self::update_barriers(&mut state, sequence, |totals| {
                        totals.notification_deferred =
                            totals.notification_deferred.saturating_add(1);
                    });
                }
                NotificationOutcome::Failed => {
                    state.notification_failed = state.notification_failed.saturating_add(1);
                    Self::update_barriers(&mut state, sequence, |totals| {
                        totals.notification_failed = totals.notification_failed.saturating_add(1);
                    });
                }
            }
        }
        self.mark_sequence_completed(sequence);
        self.changed.notify_waiters();
    }

    fn log_gap(&self, reason: EvidenceGapReason, now: i64) {
        let decision = self
            .log_throttle
            .lock()
            .expect("evidence writer log throttle lock poisoned")
            .observe_gap(reason, now);
        if let FailureLogDecision::Emit { occurrences } = decision {
            if reason.is_writer_rejection() {
                crate::warn_event!(
                    "persistence.request_evidence_writer_rejected",
                    reason = reason.as_str(),
                    occurrences = occurrences,
                );
            } else if reason.is_database_gap() {
                crate::warn_event!(
                    "persistence.request_evidence_database_gap",
                    reason = reason.as_str(),
                    occurrences = occurrences,
                );
            } else {
                crate::warn_event!(
                    "persistence.request_evidence_gap",
                    reason = reason.as_str(),
                    occurrences = occurrences,
                );
            }
        }
    }

    fn push_gap(
        state: &mut WriterRuntimeState,
        _sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        reason: EvidenceGapReason,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
        observed_at: i64,
    ) {
        state.gap_total = state.gap_total.saturating_add(1);
        let count = state.gaps_by_reason.entry(reason).or_default();
        *count = count.saturating_add(1);
        if reason == EvidenceGapReason::WorkerPanicked {
            state.worker_panics = state.worker_panics.saturating_add(1);
        }
        if state.recent_gaps.len() == RECENT_EVIDENCE_GAP_LIMIT {
            state.recent_gaps.pop_front();
        }
        state.recent_gaps.push_back(EvidenceGapSample {
            request_id: request_id.clone(),
            observed_at,
            reason,
            attempt_count,
            error_category,
        });
    }
}

struct ByteReservation {
    shared: Arc<WriterShared>,
    bytes: usize,
}

impl Drop for ByteReservation {
    fn drop(&mut self) {
        let mut state = self
            .shared
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.buffered_bytes = state.buffered_bytes.saturating_sub(self.bytes);
        drop(state);
        self.shared.changed.notify_waiters();
    }
}

struct AdmissionWaiterGuard {
    shared: Arc<WriterShared>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl AdmissionWaiterGuard {
    fn new(shared: Arc<WriterShared>, permit: tokio::sync::OwnedSemaphorePermit) -> Self {
        shared.mark_waiter_started();
        Self {
            shared,
            _permit: permit,
        }
    }
}

impl Drop for AdmissionWaiterGuard {
    fn drop(&mut self) {
        self.shared.mark_waiter_finished();
    }
}

struct PendingAdmission {
    sequence: SubmissionSequence,
    request_id: RequestRecordId,
    envelope: Option<EvidenceEnvelopeV11>,
    reservation: Option<ByteReservation>,
    shared: Arc<WriterShared>,
    completed: bool,
}

impl PendingAdmission {
    fn new(
        sequence: SubmissionSequence,
        envelope: EvidenceEnvelopeV11,
        reservation: ByteReservation,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            request_id: envelope.request_id().clone(),
            envelope: Some(envelope),
            reservation: Some(reservation),
            shared,
            completed: false,
        }
    }

    fn into_buffered(mut self) -> BufferedSubmission {
        self.completed = true;
        BufferedSubmission::new(
            self.sequence,
            self.envelope
                .take()
                .expect("pending evidence Envelope should be consumed once"),
            self.reservation
                .take()
                .expect("pending evidence byte reservation should be consumed once"),
            Arc::clone(&self.shared),
        )
    }

    fn fail(mut self, reason: EvidenceGapReason) {
        self.shared
            .record_gap(self.sequence, &self.request_id, reason, 0, None);
        self.completed = true;
    }
}

impl Drop for PendingAdmission {
    fn drop(&mut self) {
        if !self.completed {
            self.shared.record_gap(
                self.sequence,
                &self.request_id,
                EvidenceGapReason::AdmissionTaskUnavailable,
                0,
                Some(EvidenceErrorCategory::Invariant),
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmissionPhase {
    Queued,
    InFlight,
}

struct BufferedSubmission {
    sequence: SubmissionSequence,
    request_id: RequestRecordId,
    envelope: Option<EvidenceEnvelopeV11>,
    _reservation: ByteReservation,
    shared: Arc<WriterShared>,
    phase: SubmissionPhase,
    completed: bool,
}

impl BufferedSubmission {
    fn new(
        sequence: SubmissionSequence,
        envelope: EvidenceEnvelopeV11,
        reservation: ByteReservation,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            request_id: envelope.request_id().clone(),
            envelope: Some(envelope),
            _reservation: reservation,
            shared,
            phase: SubmissionPhase::Queued,
            completed: false,
        }
    }

    fn mark_in_flight(&mut self) {
        self.phase = SubmissionPhase::InFlight;
        self.shared.mark_in_flight();
    }

    fn take_envelope(&mut self) -> EvidenceEnvelopeV11 {
        self.envelope
            .take()
            .expect("buffered evidence Envelope should be consumed once")
    }

    fn complete(
        mut self,
        outcome: EvidenceSubmissionOutcome,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
    ) {
        self.shared.complete(
            self.phase,
            self.sequence,
            &self.request_id,
            outcome,
            attempt_count,
            error_category,
        );
        self.completed = true;
    }

    fn complete_inserted(mut self, attempt_count: u32) -> (SubmissionSequence, Arc<WriterShared>) {
        let sequence = self.sequence;
        let shared = Arc::clone(&self.shared);
        self.shared.complete(
            self.phase,
            self.sequence,
            &self.request_id,
            EvidenceSubmissionOutcome::Inserted,
            attempt_count,
            None,
        );
        self.completed = true;
        (sequence, shared)
    }
}

impl Drop for BufferedSubmission {
    fn drop(&mut self) {
        if !self.completed {
            self.shared.complete(
                self.phase,
                self.sequence,
                &self.request_id,
                EvidenceSubmissionOutcome::Gap(EvidenceGapReason::WorkerPanicked),
                0,
                Some(EvidenceErrorCategory::Invariant),
            );
        }
    }
}

struct PostCommitNotification {
    sequence: SubmissionSequence,
    context: Option<RequestRecordPersistedContext>,
    credit_lease: Option<CreditRuntimeLease>,
    shared: Arc<WriterShared>,
    completed: bool,
}

impl PostCommitNotification {
    fn new(
        sequence: SubmissionSequence,
        context: RequestRecordPersistedContext,
        credit_lease: Option<CreditRuntimeLease>,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            context: Some(context),
            credit_lease,
            shared,
            completed: false,
        }
    }

    fn take_context(&mut self) -> RequestRecordPersistedContext {
        self.context
            .take()
            .expect("post-commit notification context should be consumed once")
    }

    fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.credit_lease.take()
    }

    fn complete(mut self, outcome: NotificationOutcome) {
        self.shared
            .complete_notification(self.sequence, outcome, true);
        self.completed = true;
    }
}

impl Drop for PostCommitNotification {
    fn drop(&mut self) {
        if !self.completed {
            self.shared
                .complete_notification(self.sequence, NotificationOutcome::Failed, true);
        }
    }
}

/// Bounded, process-local ingress for immutable terminal Evidence Envelopes.
///
/// Once admitted, an Envelope retains its exact canonical byte reservation
/// through queueing and persistence. This is not a durable queue: process abort,
/// SIGKILL, power loss, or host loss can still lose an in-memory tail.
pub(crate) struct EvidenceWriter {
    sender: Mutex<Option<mpsc::Sender<BufferedSubmission>>>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    notification_sender: Mutex<Option<mpsc::Sender<PostCommitNotification>>>,
    notification_worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    admission_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    waiter_slots: Arc<Semaphore>,
    drain_overdue_after: Duration,
    shared: Arc<WriterShared>,
}

impl EvidenceWriter {
    #[cfg(test)]
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self::with_config(database, EvidenceWriterConfig::default())
    }

    #[cfg(test)]
    pub(crate) fn with_config(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
    ) -> Self {
        let persister: Arc<dyn EvidencePersister> = Arc::new(RepositoryEvidencePersister {
            database: Arc::clone(&database),
        });
        let sleeper: Arc<dyn RetrySleeper> = Arc::new(TokioRetrySleeper);
        Self::with_dependencies(database, config, persister, sleeper, None)
    }

    pub(crate) fn with_config_and_sink(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        sink: Arc<dyn RequestRecordPersistedSink>,
    ) -> Self {
        let persister: Arc<dyn EvidencePersister> = Arc::new(RepositoryEvidencePersister {
            database: Arc::clone(&database),
        });
        let sleeper: Arc<dyn RetrySleeper> = Arc::new(TokioRetrySleeper);
        Self::with_dependencies(database, config, persister, sleeper, Some(sink))
    }

    fn with_dependencies(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
        sink: Option<Arc<dyn RequestRecordPersistedSink>>,
    ) -> Self {
        config
            .validate()
            .expect("validated EvidenceWriterConfig should construct writer");
        let (sender, receiver) = mpsc::channel::<BufferedSubmission>(config.queue_capacity);
        let (notification_sender, notification_receiver) =
            mpsc::channel::<PostCommitNotification>(config.queue_capacity);
        let shared = Arc::new(WriterShared {
            config: config.clone(),
            state: Mutex::new(WriterRuntimeState::default()),
            log_throttle: Mutex::new(EvidenceLogThrottle::default()),
            changed: tokio::sync::Notify::new(),
        });
        let drain_overdue_after = database.operation_deadline();
        let concurrency =
            persistence_concurrency(database.backend(), database.background_capacity());
        let worker_shared = Arc::clone(&shared);
        let worker_notification_sender = notification_sender.clone();
        let worker = tokio::spawn(supervise_dispatcher(
            run_dispatcher(
                receiver,
                persister,
                sleeper,
                Arc::clone(&worker_shared),
                worker_notification_sender,
                concurrency,
            ),
            worker_shared,
        ));
        let notification_worker = tokio::spawn(run_notification_worker(
            notification_receiver,
            sink,
            Arc::clone(&shared),
        ));
        Self {
            sender: Mutex::new(Some(sender)),
            worker: Mutex::new(Some(worker)),
            notification_sender: Mutex::new(Some(notification_sender)),
            notification_worker: Mutex::new(Some(notification_worker)),
            admission_tasks: Mutex::new(Vec::new()),
            waiter_slots: Arc::new(Semaphore::new(config.max_admission_waiters)),
            drain_overdue_after,
            shared,
        }
    }

    #[cfg(test)]
    fn with_test_dependencies(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
    ) -> Self {
        Self::with_dependencies(database, config, persister, sleeper, None)
    }

    #[cfg(test)]
    fn with_test_dependencies_and_sink(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
        sink: Arc<dyn RequestRecordPersistedSink>,
    ) -> Self {
        Self::with_dependencies(database, config, persister, sleeper, Some(sink))
    }

    pub(crate) fn snapshot(&self) -> EvidenceWriterSnapshot {
        self.shared.snapshot()
    }

    fn next_sequence(&self) -> SubmissionSequence {
        self.shared.next_sequence()
    }

    pub(crate) fn allocate_submission_sequence(&self) -> SubmissionSequence {
        self.next_sequence()
    }

    pub(crate) async fn admit_submission(
        &self,
        submission: EvidenceSubmission,
    ) -> EvidenceAdmissionResult {
        self.admit(submission.sequence, submission.envelope).await
    }

    pub(crate) fn complete_freeze_gap(
        &self,
        sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        reason: EvidenceGapReason,
        category: EvidenceErrorCategory,
    ) {
        self.shared
            .record_gap(sequence, request_id, reason, 0, Some(category));
    }

    pub(crate) fn mark_finalization_started(&self) {
        self.shared.mark_finalization_started();
    }

    pub(crate) fn mark_finalization_completed(&self) {
        self.shared.mark_finalization_completed();
    }

    async fn wait_for_finalizations(&self) {
        loop {
            let changed = self.shared.changed.notified();
            if self.shared.finalizations_active() == 0 {
                return;
            }
            changed.await;
        }
    }

    /// Test ingress for exercising the same bounded detached admission used by
    /// synchronous proxy cleanup owners.
    #[cfg(test)]
    pub(crate) fn submit(&self, record: RequestRecord) -> bool {
        let sequence = self.next_sequence();
        let request_id = record.request_id.clone();
        let envelope = match EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record,
            Vec::new(),
            Vec::new(),
        ) {
            Ok(envelope) => envelope,
            Err(error) => {
                let reason = envelope_error_reason(&error);
                self.shared.record_gap(
                    sequence,
                    &request_id,
                    reason,
                    0,
                    envelope_error_category(&error),
                );
                return false;
            }
        };
        self.admit_detached(sequence, envelope).accepted()
    }

    #[cfg(test)]
    pub(crate) async fn admit_envelope(
        &self,
        envelope: EvidenceEnvelopeV11,
    ) -> EvidenceAdmissionResult {
        let submission = EvidenceSubmission::new(self.next_sequence(), envelope);
        self.admit_submission(submission).await
    }

    async fn admit(
        &self,
        sequence: SubmissionSequence,
        envelope: EvidenceEnvelopeV11,
    ) -> EvidenceAdmissionResult {
        let request_id = envelope.request_id().clone();
        let reservation = match self.shared.reserve_bytes(envelope.canonical_size_bytes()) {
            Ok(reservation) => reservation,
            Err(reason) => return self.admission_gap(sequence, &request_id, reason),
        };
        let pending =
            PendingAdmission::new(sequence, envelope, reservation, Arc::clone(&self.shared));
        let Some(sender) = self.sender_clone() else {
            pending.fail(EvidenceGapReason::WriterNotAccepting);
            return EvidenceAdmissionResult::Gap {
                sequence,
                reason: EvidenceGapReason::WriterNotAccepting,
            };
        };

        match sender.clone().try_reserve_owned() {
            Ok(permit) => {
                self.enqueue(permit, pending);
                EvidenceAdmissionResult::Accepted(sequence)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                pending.fail(EvidenceGapReason::WriterNotAccepting);
                EvidenceAdmissionResult::Gap {
                    sequence,
                    reason: EvidenceGapReason::WriterNotAccepting,
                }
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                let waiter = match Arc::clone(&self.waiter_slots).try_acquire_owned() {
                    Ok(permit) => AdmissionWaiterGuard::new(Arc::clone(&self.shared), permit),
                    Err(_) => {
                        pending.fail(EvidenceGapReason::AdmissionWaitersFull);
                        return EvidenceAdmissionResult::Gap {
                            sequence,
                            reason: EvidenceGapReason::AdmissionWaitersFull,
                        };
                    }
                };
                let wait = sender.reserve_owned();
                let result = tokio::time::timeout(
                    Duration::from_millis(self.shared.config.admission_wait_timeout_ms),
                    wait,
                )
                .await;
                drop(waiter);
                match result {
                    Ok(Ok(permit)) => {
                        self.enqueue(permit, pending);
                        EvidenceAdmissionResult::Accepted(sequence)
                    }
                    Ok(Err(_)) => {
                        pending.fail(EvidenceGapReason::WriterNotAccepting);
                        EvidenceAdmissionResult::Gap {
                            sequence,
                            reason: EvidenceGapReason::WriterNotAccepting,
                        }
                    }
                    Err(_) => {
                        pending.fail(EvidenceGapReason::AdmissionTimeout);
                        EvidenceAdmissionResult::Gap {
                            sequence,
                            reason: EvidenceGapReason::AdmissionTimeout,
                        }
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn admit_detached(
        &self,
        sequence: SubmissionSequence,
        envelope: EvidenceEnvelopeV11,
    ) -> EvidenceAdmissionResult {
        let request_id = envelope.request_id().clone();
        let reservation = match self.shared.reserve_bytes(envelope.canonical_size_bytes()) {
            Ok(reservation) => reservation,
            Err(reason) => return self.admission_gap(sequence, &request_id, reason),
        };
        let pending =
            PendingAdmission::new(sequence, envelope, reservation, Arc::clone(&self.shared));
        let Some(sender) = self.sender_clone() else {
            pending.fail(EvidenceGapReason::WriterNotAccepting);
            return EvidenceAdmissionResult::Gap {
                sequence,
                reason: EvidenceGapReason::WriterNotAccepting,
            };
        };
        match sender.clone().try_reserve_owned() {
            Ok(permit) => {
                self.enqueue(permit, pending);
                EvidenceAdmissionResult::Accepted(sequence)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                pending.fail(EvidenceGapReason::WriterNotAccepting);
                EvidenceAdmissionResult::Gap {
                    sequence,
                    reason: EvidenceGapReason::WriterNotAccepting,
                }
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                let waiter = match Arc::clone(&self.waiter_slots).try_acquire_owned() {
                    Ok(permit) => AdmissionWaiterGuard::new(Arc::clone(&self.shared), permit),
                    Err(_) => {
                        pending.fail(EvidenceGapReason::AdmissionWaitersFull);
                        return EvidenceAdmissionResult::Gap {
                            sequence,
                            reason: EvidenceGapReason::AdmissionWaitersFull,
                        };
                    }
                };
                let shared = Arc::clone(&self.shared);
                let timeout = Duration::from_millis(shared.config.admission_wait_timeout_ms);
                let task = tokio::spawn(async move {
                    let result = tokio::time::timeout(timeout, sender.reserve_owned()).await;
                    drop(waiter);
                    match result {
                        Ok(Ok(permit)) => {
                            shared.mark_enqueued();
                            permit.send(pending.into_buffered());
                        }
                        Ok(Err(_)) => {
                            pending.fail(EvidenceGapReason::WriterNotAccepting);
                        }
                        Err(_) => {
                            pending.fail(EvidenceGapReason::AdmissionTimeout);
                        }
                    }
                });
                let mut tasks = self
                    .admission_tasks
                    .lock()
                    .expect("evidence admission task registry lock poisoned");
                tasks.retain(|task| !task.is_finished());
                tasks.push(task);
                EvidenceAdmissionResult::Accepted(sequence)
            }
        }
    }

    fn sender_clone(&self) -> Option<mpsc::Sender<BufferedSubmission>> {
        self.sender
            .lock()
            .expect("evidence writer sender lock poisoned")
            .as_ref()
            .cloned()
    }

    fn enqueue(&self, permit: mpsc::OwnedPermit<BufferedSubmission>, pending: PendingAdmission) {
        self.shared.mark_enqueued();
        permit.send(pending.into_buffered());
    }

    fn admission_gap(
        &self,
        sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        reason: EvidenceGapReason,
    ) -> EvidenceAdmissionResult {
        self.shared
            .record_gap(sequence, request_id, reason, 0, None);
        EvidenceAdmissionResult::Gap { sequence, reason }
    }

    pub(crate) async fn flush(&self) -> Option<super::EvidenceFlushReport> {
        self.wait_for_finalizations().await;
        let started_at = Instant::now();
        let (target, receiver) = self.shared.register_flush_barrier()?;
        let barrier = receiver
            .await
            .expect("registered Evidence flush barrier should remain owned by writer state");
        let report = super::EvidenceFlushReport {
            target_sequence: target,
            completed_sequence: Some(barrier.completed_sequence),
            inserted: barrier.totals.inserted,
            already_persisted: barrier.totals.already_persisted,
            conflicts: barrier.totals.conflicts,
            gaps: barrier.totals.gaps,
            retry_attempts: barrier.totals.retry_attempts,
            notification_completed: barrier.totals.notification_completed,
            notification_deferred: barrier.totals.notification_deferred,
            notification_failed: barrier.totals.notification_failed,
            admission_waiters_high_water: barrier.admission_waiters_high_water,
            elapsed_ms: duration_millis(started_at.elapsed()),
        };
        self.shared.set_last_flush_report(report.clone());
        Some(report)
    }

    pub(crate) async fn close_and_drain(&self) -> super::EvidenceDrainReport {
        self.wait_for_finalizations().await;
        let started_at = Instant::now();
        let (owns_drain, barrier) = self.shared.begin_drain();
        if !owns_drain {
            loop {
                let changed = self.shared.changed.notified();
                if let Some(report) = self.snapshot().last_drain_report {
                    return report;
                }
                changed.await;
            }
        }
        crate::info_event!("persistence.request_record_drain_started");

        let admission_tasks = {
            let mut tasks = self
                .admission_tasks
                .lock()
                .expect("evidence admission task registry lock poisoned");
            std::mem::take(&mut *tasks)
        };
        for task in admission_tasks {
            let _ = task.await;
        }
        loop {
            let changed = self.shared.changed.notified();
            if self.snapshot().admission_waiters == 0 {
                break;
            }
            changed.await;
        }

        let sender = self
            .sender
            .lock()
            .expect("evidence writer sender lock poisoned")
            .take();
        drop(sender);
        let worker = self
            .worker
            .lock()
            .expect("evidence writer worker lock poisoned")
            .take();
        if let Some(mut worker) = worker {
            let overdue = tokio::time::sleep(self.drain_overdue_after);
            tokio::pin!(overdue);
            let result = tokio::select! {
                result = &mut worker => result,
                () = &mut overdue => {
                    crate::warn_event!(
                        "persistence.request_record_drain_overdue",
                        pending = self.snapshot().queue_depth,
                        in_flight = self.snapshot().in_flight,
                        operation_deadline_ms = self.drain_overdue_after.as_millis(),
                    );
                    worker.await
                }
            };
            if let Err(error) = result {
                crate::error_event!(
                    "persistence.request_record_worker_join_failed",
                    panicked = error.is_panic(),
                    cancelled = error.is_cancelled(),
                );
                self.shared.transition_to_failed();
            }
        }

        let notification_sender = self
            .notification_sender
            .lock()
            .expect("post-commit notification sender lock poisoned")
            .take();
        drop(notification_sender);
        let notification_worker = self
            .notification_worker
            .lock()
            .expect("post-commit notification worker lock poisoned")
            .take();
        if let Some(mut notification_worker) = notification_worker {
            let overdue = tokio::time::sleep(self.drain_overdue_after);
            tokio::pin!(overdue);
            let result = tokio::select! {
                result = &mut notification_worker => result,
                () = &mut overdue => {
                    crate::warn_event!(
                        "request_evidence.persisted_sink_drain_overdue",
                        pending = self.snapshot().notification_pending,
                        operation_deadline_ms = self.drain_overdue_after.as_millis(),
                    );
                    notification_worker.await
                }
            };
            if let Err(error) = result {
                crate::error_event!(
                    "request_evidence.persisted_sink_worker_join_failed",
                    panicked = error.is_panic(),
                    cancelled = error.is_cancelled(),
                );
            }
        }

        let (target_sequence, completed_sequence, totals) = match barrier {
            Some((target, receiver)) => {
                let barrier = receiver.await.expect(
                    "registered Evidence drain barrier should remain owned by writer state",
                );
                (
                    Some(target),
                    Some(barrier.completed_sequence),
                    barrier.totals,
                )
            }
            None => (None, None, BarrierTotals::default()),
        };
        let report = super::EvidenceDrainReport {
            target_sequence,
            completed_sequence,
            inserted: totals.inserted,
            already_persisted: totals.already_persisted,
            conflicts: totals.conflicts,
            gaps: totals.gaps,
            notification_completed: totals.notification_completed,
            notification_deferred: totals.notification_deferred,
            notification_failed: totals.notification_failed,
            elapsed_ms: duration_millis(started_at.elapsed()),
        };
        self.shared.set_last_drain_report(report.clone());
        if self.shared.lifecycle() != EvidenceWriterLifecycle::Failed {
            self.shared.transition_to_closed();
        }
        crate::info_event!(
            "persistence.request_record_drain_completed",
            inserted = report.inserted,
            already_persisted = report.already_persisted,
            conflicts = report.conflicts,
            gaps = report.gaps,
            notification_completed = report.notification_completed,
            notification_deferred = report.notification_deferred,
            notification_failed = report.notification_failed,
            elapsed_ms = report.elapsed_ms,
        );
        report
    }
}

async fn supervise_dispatcher<F>(dispatcher: F, shared: Arc<WriterShared>)
where
    F: Future<Output = ()> + Send,
{
    if AssertUnwindSafe(dispatcher).catch_unwind().await.is_err() {
        shared.transition_to_failed();
        crate::error_event!("persistence.request_record_dispatcher_panicked");
    }
}

async fn run_dispatcher(
    mut receiver: mpsc::Receiver<BufferedSubmission>,
    persister: Arc<dyn EvidencePersister>,
    sleeper: Arc<dyn RetrySleeper>,
    shared: Arc<WriterShared>,
    notification_sender: mpsc::Sender<PostCommitNotification>,
    concurrency: usize,
) {
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        if tasks.len() >= concurrency {
            if let Some(result) = tasks.join_next().await
                && let Err(error) = result
            {
                crate::error_event!(
                    "persistence.request_record_worker_join_failed",
                    panicked = error.is_panic(),
                    cancelled = error.is_cancelled(),
                );
            }
            continue;
        }

        tokio::select! {
            biased;
            result = tasks.join_next(), if !tasks.is_empty() => {
                if let Some(Err(error)) = result {
                    crate::error_event!(
                        "persistence.request_record_worker_join_failed",
                        panicked = error.is_panic(),
                        cancelled = error.is_cancelled(),
                    );
                }
            }
            submission = receiver.recv() => {
                let Some(mut submission) = submission else {
                    break;
                };
                submission.mark_in_flight();
                let persister = Arc::clone(&persister);
                let sleeper = Arc::clone(&sleeper);
                let notification_sender = notification_sender.clone();
                tasks.spawn(async move {
                    process_submission(
                        persister.as_ref(),
                        sleeper.as_ref(),
                        submission,
                        &notification_sender,
                    )
                    .await;
                });
            }
        }
    }

    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            crate::error_event!(
                "persistence.request_record_worker_join_failed",
                panicked = error.is_panic(),
                cancelled = error.is_cancelled(),
            );
        }
    }
    shared.changed.notify_waiters();
}

async fn process_submission(
    persister: &dyn EvidencePersister,
    sleeper: &dyn RetrySleeper,
    mut submission: BufferedSubmission,
    notification_sender: &mpsc::Sender<PostCommitNotification>,
) {
    let envelope = submission.take_envelope();
    let request_id = envelope.request_id().as_str().to_string();
    let config = submission.shared.config.clone();
    let mut attempt_count = 1_u32;
    let mut transient_categories = BTreeSet::new();

    loop {
        crate::debug_event!(
            "persistence.request_record_attempt",
            request_id = &request_id,
            attempt = attempt_count,
        );
        let attempt = AssertUnwindSafe(persister.persist(&envelope))
            .catch_unwind()
            .await;
        let result = match attempt {
            Ok(result) => result,
            Err(_) => {
                if let Some(lease) = envelope.take_credit_lease() {
                    lease.release().await;
                }
                submission.complete(
                    EvidenceSubmissionOutcome::Gap(EvidenceGapReason::WorkerPanicked),
                    attempt_count,
                    Some(EvidenceErrorCategory::Invariant),
                );
                crate::error_event!(
                    "persistence.request_record_attempt_panicked",
                    request_id = &request_id,
                    attempt = attempt_count,
                );
                return;
            }
        };

        match result {
            Ok(PersistOutcome::Inserted {
                request_record_id,
                credit_account,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                let credit_lease = envelope.take_credit_lease();
                let context = RequestRecordPersistedContext {
                    request_record_id,
                    request_id: request_id.clone(),
                    api_key_id: envelope.request_record().api_key.id,
                    completed_at: envelope.request_record().timing.completed_at,
                    credit_account,
                    #[cfg(test)]
                    final_error_stage: (envelope.request_record().outcome.status
                        != crate::schema::enum_def::RequestRecordStatus::Success)
                        .then_some(envelope.request_record().outcome.stage),
                    #[cfg(test)]
                    response_visibility: envelope.request_record().outcome.visibility,
                };
                crate::debug_event!(
                    "persistence.request_record_inserted",
                    request_id = &request_id,
                    attempt = attempt_count,
                );
                dispatch_post_commit_notification(
                    notification_sender,
                    submission,
                    attempt_count,
                    context,
                    credit_lease,
                )
                .await;
                return;
            }
            Ok(PersistOutcome::AlreadyPersisted { .. }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                if let Some(lease) = envelope.take_credit_lease() {
                    lease.release().await;
                }
                submission.complete(
                    EvidenceSubmissionOutcome::AlreadyPersisted,
                    attempt_count,
                    None,
                );
                crate::debug_event!(
                    "persistence.request_record_already_persisted",
                    request_id = &request_id,
                    attempt = attempt_count,
                );
                return;
            }
            Ok(PersistOutcome::Conflict {
                existing_request_record_id,
                conflict_kind,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                if let Some(lease) = envelope.take_credit_lease() {
                    lease.release().await;
                }
                let reason = match conflict_kind {
                    EvidenceConflictKind::ConflictingTerminal => {
                        EvidenceGapReason::ConflictingTerminal
                    }
                    EvidenceConflictKind::RecordWithoutReceipt => {
                        EvidenceGapReason::RecordWithoutReceipt
                    }
                };
                submission.complete(
                    EvidenceSubmissionOutcome::Conflict(reason),
                    attempt_count,
                    None,
                );
                crate::warn_event!(
                    "persistence.request_record_conflict",
                    request_id = &request_id,
                    existing_request_record_id = existing_request_record_id,
                    schema_version = envelope.schema_version(),
                    digest_prefix = &envelope.content_sha256()[..12],
                    reason = reason.as_str(),
                );
                return;
            }
            Err(error) if error.is_transient() && attempt_count < config.max_persist_attempts => {
                let category = error.category();
                transient_categories.insert(category);
                let delay = retry_delay(&config, envelope.request_id(), attempt_count);
                submission.shared.record_retry_scheduled(
                    submission.sequence,
                    category,
                    attempt_count,
                    delay,
                );
                sleeper.sleep(delay).await;
                attempt_count += 1;
            }
            Err(error) => {
                let category = error.category();
                let transient = error.is_transient();
                if let Some(lease) = envelope.take_credit_lease() {
                    lease.release().await;
                }
                submission
                    .shared
                    .record_persistence_terminal_failure(transient);
                let reason = if transient {
                    EvidenceGapReason::RetryExhausted
                } else {
                    EvidenceGapReason::PermanentPersistenceError
                };
                submission.complete(
                    EvidenceSubmissionOutcome::Gap(reason),
                    attempt_count,
                    Some(category),
                );
                return;
            }
        }
    }
}

async fn dispatch_post_commit_notification(
    sender: &mpsc::Sender<PostCommitNotification>,
    submission: BufferedSubmission,
    attempt_count: u32,
    context: RequestRecordPersistedContext,
    credit_lease: Option<CreditRuntimeLease>,
) {
    match sender.clone().try_reserve_owned() {
        Ok(permit) => {
            let (sequence, shared) = submission.complete_inserted(attempt_count);
            shared.mark_notification_pending();
            permit.send(PostCommitNotification::new(
                sequence,
                context,
                credit_lease,
                shared,
            ));
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            let (sequence, shared) = submission.complete_inserted(attempt_count);
            shared.complete_notification(sequence, NotificationOutcome::Deferred, false);
            crate::warn_event!(
                "request_evidence.persisted_sink_deferred",
                reason = "queue_full",
            );
            if let Some(lease) = credit_lease {
                lease.release().await;
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            let (sequence, shared) = submission.complete_inserted(attempt_count);
            shared.complete_notification(sequence, NotificationOutcome::Deferred, false);
            crate::warn_event!(
                "request_evidence.persisted_sink_deferred",
                reason = "worker_closed",
            );
            if let Some(lease) = credit_lease {
                lease.release().await;
            }
        }
    }
}

async fn run_notification_worker(
    mut receiver: mpsc::Receiver<PostCommitNotification>,
    sink: Option<Arc<dyn RequestRecordPersistedSink>>,
    shared: Arc<WriterShared>,
) {
    while let Some(mut notification) = receiver.recv().await {
        let Some(sink) = sink.as_ref() else {
            if let Some(lease) = notification.take_credit_lease() {
                lease.release().await;
            }
            notification.complete(NotificationOutcome::Deferred);
            continue;
        };
        let context = notification.take_context();
        let outcome = match AssertUnwindSafe(sink.on_request_record_persisted(context))
            .catch_unwind()
            .await
        {
            Ok(Ok(())) => NotificationOutcome::Completed,
            Ok(Err(RequestRecordPersistedSinkError::IngestFailed)) => {
                crate::warn_event!(
                    "request_evidence.persisted_sink_failed",
                    reason = "ingest_failed",
                );
                NotificationOutcome::Failed
            }
            Err(_) => {
                crate::error_event!(
                    "request_evidence.persisted_sink_panicked",
                    reason = "sink_panicked",
                );
                NotificationOutcome::Failed
            }
        };
        if let Some(lease) = notification.take_credit_lease() {
            lease.release().await;
        }
        notification.complete(outcome);
    }
    shared.changed.notify_waiters();
}

fn record_recoveries(
    shared: &WriterShared,
    categories: &BTreeSet<EvidenceErrorCategory>,
    attempt_count: u32,
) {
    for category in categories {
        shared.record_recovery(*category, attempt_count);
    }
}

fn retry_delay(
    config: &EvidenceWriterConfig,
    request_id: &RequestRecordId,
    failed_attempt: u32,
) -> Duration {
    let shift = failed_attempt.saturating_sub(1).min(63);
    let exponential = config
        .retry_initial_backoff_ms
        .saturating_mul(1_u64 << shift)
        .min(config.retry_max_backoff_ms);
    let jitter_span = exponential / 5;
    let floor = exponential.saturating_sub(jitter_span);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in request_id
        .as_str()
        .bytes()
        .chain(failed_attempt.to_le_bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let jitter = if jitter_span == 0 {
        0
    } else {
        hash % (jitter_span + 1)
    };
    Duration::from_millis(floor.saturating_add(jitter))
}

#[cfg(test)]
fn envelope_error_reason(error: &EvidenceEnvelopeValidationError) -> EvidenceGapReason {
    match error {
        EvidenceEnvelopeValidationError::CanonicalEncodingFailed => {
            EvidenceGapReason::CanonicalEncodingFailed
        }
        _ => EvidenceGapReason::FreezeInvalid,
    }
}

fn persistence_concurrency(backend: DatabaseBackendKind, background_capacity: usize) -> usize {
    match backend {
        DatabaseBackendKind::Sqlite => 1,
        DatabaseBackendKind::Postgres => background_capacity.clamp(1, 4),
    }
}

#[cfg(test)]
fn envelope_error_category(
    error: &EvidenceEnvelopeValidationError,
) -> Option<EvidenceErrorCategory> {
    Some(match error {
        EvidenceEnvelopeValidationError::CanonicalEncodingFailed => EvidenceErrorCategory::Encoding,
        _ => EvidenceErrorCategory::Validation,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(i64::MAX)
}

fn duration_millis(duration: Duration) -> u64 {
    duration.as_millis().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

    use super::*;
    use crate::{
        config::DatabaseIoConfig,
        database::{
            TestDatabase, error::PersistenceError, runtime::DatabaseWorkload,
            test_support::TestPostgresAdvisoryLock,
        },
        schema::enum_def::{
            ActualResponseMode, DownstreamProtocol, ModelKind, RequestOperation, RequestStreamMode,
            ResponseVisibility, UpstreamProfileType, UpstreamProtocol,
        },
        service::{
            artifact::{
                ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
                ArtifactInitialManifestV4, ArtifactKindV4, FailedArtifactManifestInputV4,
            },
            request_evidence::{
                ApiKeySnapshot, DiagnosticCollectorV3, ModelSnapshot, ProviderSnapshot,
                RequestRecordId, RequestRecordInput, RequestTiming, RequestTimingInput,
                SourceSnapshot, TargetSnapshot, TerminalOutcome, UpstreamSnapshot, normalize_url,
            },
            source_selector::SourceSelectionReason,
        },
    };
    use tokio::sync::{Mutex as TokioMutex, Notify};

    fn record(request_id: &str) -> RequestRecord {
        RequestRecord::try_new(RequestRecordInput {
            request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: 1,
                name: "test key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: None,
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "POST".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
            requested_model_name: Some("model".to_string()),
            base_requested_model_name: Some("model".to_string()),
            resolved_patch_suffix: None,
            target: Some(TargetSnapshot {
                provider: ProviderSnapshot {
                    id: 2,
                    provider_key: "provider".to_string(),
                    name: "Provider".to_string(),
                },
                model: ModelSnapshot {
                    id: 3,
                    name: "model".to_string(),
                    real_model_name: "upstream-model".to_string(),
                    model_kind: ModelKind::Chat,
                },
                source: Some(SourceSnapshot {
                    id: 4,
                    profile_type: UpstreamProfileType::Openai,
                    base_url: normalize_url("https://example.com/v1"),
                    upstream_protocol: UpstreamProtocol::Openai,
                    selection_reason: SourceSelectionReason::ProtocolMatch,
                    provider_key: None,
                }),
            }),
            upstream: Some(UpstreamSnapshot {
                method: Some("POST".to_string()),
                request_url: normalize_url("https://example.com/v1/chat/completions"),
                http_status: Some(200),
            }),
            upstream_outcome: crate::schema::enum_def::UpstreamOutcome::Succeeded,
            actual_response_mode: ActualResponseMode::NonStreaming,
            downstream_http_status: Some(200),
            outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
            timing: RequestTiming::try_new(RequestTimingInput {
                received_at: 1_700_000_000_000,
                total_duration_ms: 10,
                upstream_request_sent_after_ms: Some(1),
                upstream_response_headers_after_ms: Some(2),
                upstream_first_body_chunk_after_ms: Some(3),
                first_response_body_after_ms: Some(4),
                first_token_after_ms: None,
                max_upstream_response_idle_ms: Some(1),
            })
            .expect("timing should be valid"),
        })
        .expect("record should be valid")
    }

    fn envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .expect("test RequestRecord should form a valid Envelope")
    }

    fn full_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        let events = DiagnosticCollectorV3::full_contract_for_test(
            record.request_id.clone(),
            &"writer-target.".repeat(128),
        )
        .into_events();
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, events, Vec::new())
            .expect("full diagnostic Envelope should be valid")
    }

    fn writer_config(
        queue_capacity: usize,
        max_admission_waiters: usize,
        admission_wait_timeout_ms: u64,
        max_buffered_bytes: usize,
    ) -> EvidenceWriterConfig {
        EvidenceWriterConfig {
            queue_capacity,
            max_admission_waiters,
            admission_wait_timeout_ms,
            max_buffered_bytes,
            ..EvidenceWriterConfig::default()
        }
    }

    async fn wait_for_writer_snapshot(
        writer: &EvidenceWriter,
        predicate: impl Fn(&EvidenceWriterSnapshot) -> bool,
    ) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let changed = writer.shared.changed.notified();
                let snapshot = writer.snapshot();
                if predicate(&snapshot) {
                    return;
                }
                changed.await;
            }
        })
        .await
        .expect("writer snapshot condition should become true");
    }

    async fn wait_for_flush_barrier(writer: &EvidenceWriter, target: u64) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let changed = writer.shared.changed.notified();
                if writer
                    .shared
                    .state
                    .lock()
                    .expect("writer state lock should not be poisoned")
                    .flush_barriers
                    .contains_key(&target)
                {
                    return;
                }
                changed.await;
            }
        })
        .await
        .expect("flush barrier should register");
    }

    #[derive(Default)]
    struct CapturingSink(TokioMutex<Vec<RequestRecordPersistedContext>>);

    #[async_trait::async_trait]
    impl RequestRecordPersistedSink for CapturingSink {
        async fn on_request_record_persisted(
            &self,
            context: RequestRecordPersistedContext,
        ) -> Result<(), RequestRecordPersistedSinkError> {
            self.0.lock().await.push(context);
            Ok(())
        }
    }

    struct FirstCallBlockingSink {
        first: AtomicBool,
        started: Notify,
        release: Notify,
    }

    impl FirstCallBlockingSink {
        fn new() -> Self {
            Self {
                first: AtomicBool::new(true),
                started: Notify::new(),
                release: Notify::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl RequestRecordPersistedSink for FirstCallBlockingSink {
        async fn on_request_record_persisted(
            &self,
            _context: RequestRecordPersistedContext,
        ) -> Result<(), RequestRecordPersistedSinkError> {
            if self.first.swap(false, Ordering::AcqRel) {
                self.started.notify_one();
                self.release.notified().await;
            }
            Ok(())
        }
    }

    struct BlockingMetricsSink {
        metrics: Arc<crate::service::metrics::MetricsService>,
        first: AtomicBool,
        started: Notify,
        release: Notify,
    }

    impl BlockingMetricsSink {
        fn new(metrics: Arc<crate::service::metrics::MetricsService>) -> Self {
            Self {
                metrics,
                first: AtomicBool::new(true),
                started: Notify::new(),
                release: Notify::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl RequestRecordPersistedSink for BlockingMetricsSink {
        async fn on_request_record_persisted(
            &self,
            context: RequestRecordPersistedContext,
        ) -> Result<(), RequestRecordPersistedSinkError> {
            if self.first.swap(false, Ordering::AcqRel) {
                self.started.notify_one();
                self.release.notified().await;
            }
            self.metrics.on_request_record_persisted(context).await
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum TerminalSinkMode {
        Fail,
        Panic,
    }

    struct TerminalSink(TerminalSinkMode);

    #[async_trait::async_trait]
    impl RequestRecordPersistedSink for TerminalSink {
        async fn on_request_record_persisted(
            &self,
            _context: RequestRecordPersistedContext,
        ) -> Result<(), RequestRecordPersistedSinkError> {
            match self.0 {
                TerminalSinkMode::Fail => Err(RequestRecordPersistedSinkError::IngestFailed),
                TerminalSinkMode::Panic => panic!("scripted notification panic sentinel"),
            }
        }
    }

    struct OrderedFanoutSink {
        index: usize,
        mode: Option<TerminalSinkMode>,
        seen: Arc<TokioMutex<Vec<usize>>>,
    }

    #[async_trait::async_trait]
    impl RequestRecordPersistedSink for OrderedFanoutSink {
        async fn on_request_record_persisted(
            &self,
            _context: RequestRecordPersistedContext,
        ) -> Result<(), RequestRecordPersistedSinkError> {
            self.seen.lock().await.push(self.index);
            match self.mode {
                None => Ok(()),
                Some(TerminalSinkMode::Fail) => Err(RequestRecordPersistedSinkError::IngestFailed),
                Some(TerminalSinkMode::Panic) => panic!("fanout panic isolation sentinel"),
            }
        }
    }

    #[derive(Debug)]
    enum PersistStep {
        Outcome(PersistOutcome),
        Error(EvidencePersistenceError),
        Panic,
    }

    struct ScriptedPersister {
        steps: TokioMutex<VecDeque<PersistStep>>,
        calls: AtomicUsize,
        observed_envelopes: TokioMutex<Vec<(String, usize)>>,
    }

    impl ScriptedPersister {
        fn new(steps: impl IntoIterator<Item = PersistStep>) -> Self {
            Self {
                steps: TokioMutex::new(steps.into_iter().collect()),
                calls: AtomicUsize::new(0),
                observed_envelopes: TokioMutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::Acquire)
        }

        async fn observed_envelopes(&self) -> Vec<(String, usize)> {
            self.observed_envelopes.lock().await.clone()
        }
    }

    #[async_trait::async_trait]
    impl EvidencePersister for ScriptedPersister {
        async fn persist(
            &self,
            envelope: &EvidenceEnvelopeV11,
        ) -> Result<PersistOutcome, EvidencePersistenceError> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            self.observed_envelopes.lock().await.push((
                envelope.content_sha256().to_string(),
                envelope.artifact_initial_manifests().len(),
            ));
            match self
                .steps
                .lock()
                .await
                .pop_front()
                .expect("scripted Evidence persistence step should exist")
            {
                PersistStep::Outcome(outcome) => Ok(outcome),
                PersistStep::Error(error) => Err(error),
                PersistStep::Panic => panic!("scripted safe panic sentinel"),
            }
        }
    }

    struct FirstCallBlockingPersister {
        first: AtomicBool,
        next_id: AtomicI64,
        started: Notify,
        release: Notify,
    }

    impl FirstCallBlockingPersister {
        fn new() -> Self {
            Self {
                first: AtomicBool::new(true),
                next_id: AtomicI64::new(100),
                started: Notify::new(),
                release: Notify::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl EvidencePersister for FirstCallBlockingPersister {
        async fn persist(
            &self,
            _envelope: &EvidenceEnvelopeV11,
        ) -> Result<PersistOutcome, EvidencePersistenceError> {
            if self.first.swap(false, Ordering::AcqRel) {
                self.started.notify_one();
                self.release.notified().await;
            }
            Ok(PersistOutcome::Inserted {
                request_record_id: self.next_id.fetch_add(1, Ordering::AcqRel),
                credit_account: None,
            })
        }
    }

    #[derive(Default)]
    struct CapturingSleeper(TokioMutex<Vec<Duration>>);

    #[async_trait::async_trait]
    impl RetrySleeper for CapturingSleeper {
        async fn sleep(&self, delay: Duration) {
            self.0.lock().await.push(delay);
            tokio::task::yield_now().await;
        }
    }

    struct BlockingSleeper {
        delays: TokioMutex<Vec<Duration>>,
        started: Notify,
        release: Notify,
    }

    impl BlockingSleeper {
        fn new() -> Self {
            Self {
                delays: TokioMutex::new(Vec::new()),
                started: Notify::new(),
                release: Notify::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl RetrySleeper for BlockingSleeper {
        async fn sleep(&self, delay: Duration) {
            self.delays.lock().await.push(delay);
            self.started.notify_one();
            self.release.notified().await;
        }
    }

    #[test]
    fn dispatcher_concurrency_respects_backend_and_background_capacity() {
        assert_eq!(persistence_concurrency(DatabaseBackendKind::Sqlite, 32), 1);
        assert_eq!(persistence_concurrency(DatabaseBackendKind::Postgres, 1), 1);
        assert_eq!(persistence_concurrency(DatabaseBackendKind::Postgres, 3), 3);
        assert_eq!(
            persistence_concurrency(DatabaseBackendKind::Postgres, 32),
            4
        );
    }

    #[test]
    fn retry_jitter_and_failure_log_throttle_are_deterministic() {
        let config = EvidenceWriterConfig::default();
        let request_id = RequestRecordId::parse("10000000-0000-4000-8000-000000000001")
            .expect("request id should be valid");
        for failed_attempt in 1..=4 {
            let first = retry_delay(&config, &request_id, failed_attempt);
            let second = retry_delay(&config, &request_id, failed_attempt);
            assert_eq!(first, second);
            let exponential = config
                .retry_initial_backoff_ms
                .saturating_mul(1_u64 << (failed_attempt - 1))
                .min(config.retry_max_backoff_ms);
            assert!(first >= Duration::from_millis(exponential - exponential / 5));
            assert!(first <= Duration::from_millis(exponential));
        }

        let mut throttle = EvidenceLogThrottle::default();
        assert_eq!(
            throttle.observe_gap(EvidenceGapReason::AdmissionTimeout, 1_000),
            FailureLogDecision::Emit { occurrences: 1 }
        );
        assert_eq!(
            throttle.observe_gap(EvidenceGapReason::AdmissionTimeout, 1_001),
            FailureLogDecision::Suppress
        );
        assert_eq!(
            throttle.observe_gap(
                EvidenceGapReason::AdmissionTimeout,
                1_000 + EVIDENCE_FAILURE_LOG_WINDOW_MS,
            ),
            FailureLogDecision::Emit { occurrences: 2 }
        );

        assert_eq!(
            throttle.observe_persistence_failure(EvidenceErrorCategory::Connection, 2_000),
            FailureLogDecision::Emit { occurrences: 1 }
        );
        assert_eq!(
            throttle.observe_persistence_failure(EvidenceErrorCategory::Connection, 2_001),
            FailureLogDecision::Suppress
        );
        assert_eq!(
            throttle.observe_persistence_recovery(EvidenceErrorCategory::Connection),
            Some(1)
        );
        assert_eq!(
            throttle.observe_persistence_recovery(EvidenceErrorCategory::Connection),
            None
        );
    }

    #[tokio::test]
    async fn dispatcher_supervisor_marks_unexpected_exit_failed_and_closes_admission() {
        let shared = Arc::new(WriterShared {
            config: EvidenceWriterConfig::default(),
            state: Mutex::new(WriterRuntimeState::default()),
            log_throttle: Mutex::new(EvidenceLogThrottle::default()),
            changed: Notify::new(),
        });

        supervise_dispatcher(
            async {
                panic!("scripted dispatcher panic sentinel");
            },
            Arc::clone(&shared),
        )
        .await;

        assert_eq!(shared.lifecycle(), EvidenceWriterLifecycle::Failed);
        assert!(matches!(
            shared.reserve_bytes(1),
            Err(EvidenceGapReason::WriterNotAccepting)
        ));
    }

    #[tokio::test]
    async fn transient_failures_retry_the_same_frozen_v4_artifacts_with_jitter_and_recovery() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-retry-recovery.sqlite").await;
        let runtime = database.runtime();
        let persister = Arc::new(ScriptedPersister::new([
            PersistStep::Error(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SqliteBusy,
            }),
            PersistStep::Error(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::Connection,
            }),
            PersistStep::Outcome(PersistOutcome::Inserted {
                request_record_id: 41,
                credit_account: None,
            }),
        ]));
        let sleeper = Arc::new(CapturingSleeper::default());
        let config = EvidenceWriterConfig::default();
        let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper.clone();
        let writer = EvidenceWriter::with_test_dependencies(
            runtime,
            config.clone(),
            persister_dependency,
            sleeper_dependency,
        );
        let request_id = RequestRecordId::parse("11000000-0000-4000-8000-000000000001")
            .expect("request id should be valid");
        let record = record(request_id.as_str());
        let failed_artifact =
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id.clone(),
                artifact_kind: ArtifactKindV4::DownstreamRequest,
                failure_code: ArtifactFailureCodeV4::BodyReadFailed,
                content_type: ArtifactContentTypeV4::Unknown,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: None,
                captured_at: 1_700_000_000_000,
            })
            .expect("failed Artifact retry fixture should be valid");
        let frozen = EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record,
            Vec::new(),
            vec![failed_artifact],
        )
        .expect("Artifact retry Envelope should be valid");
        let expected_digest = frozen.content_sha256().to_string();

        assert!(writer.admit_envelope(frozen).await.accepted());
        writer.close_and_drain().await;

        assert_eq!(persister.calls(), 3);
        assert_eq!(
            persister.observed_envelopes().await,
            vec![(expected_digest, 1); 3],
            "retry must reuse the same frozen V4 Envelope and never recapture an Artifact",
        );
        assert_eq!(
            *sleeper.0.lock().await,
            vec![
                retry_delay(&config, &request_id, 1),
                retry_delay(&config, &request_id, 2),
            ]
        );
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.inserted, 1);
        assert_eq!(snapshot.retry_attempts, 2);
        assert_eq!(snapshot.retry_exhausted, 0);
        assert_eq!(snapshot.permanent_failures, 0);
        assert_eq!(snapshot.gap_total, 0);
        assert!(snapshot.last_error_at.is_some());
        assert!(snapshot.last_recovery_at.is_some());
        assert!(snapshot.last_success_at.is_some());
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn retry_exhaustion_and_permanent_failure_complete_one_typed_gap_each() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-retry-terminal.sqlite").await;
        let runtime = database.runtime();
        let transient = EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::Execution,
        };
        let persister = Arc::new(ScriptedPersister::new([
            PersistStep::Error(transient),
            PersistStep::Error(transient),
            PersistStep::Error(transient),
            PersistStep::Error(EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Constraint,
            }),
        ]));
        let sleeper = Arc::new(CapturingSleeper::default());
        let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper.clone();
        let writer = EvidenceWriter::with_test_dependencies(
            runtime,
            EvidenceWriterConfig::default(),
            persister_dependency,
            sleeper_dependency,
        );

        assert!(writer.submit(record("12000000-0000-4000-8000-000000000001")));
        assert!(writer.submit(record("12000000-0000-4000-8000-000000000002")));
        writer.close_and_drain().await;

        assert_eq!(persister.calls(), 4);
        assert_eq!(sleeper.0.lock().await.len(), 2);
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.retry_attempts, 2);
        assert_eq!(snapshot.retry_exhausted, 1);
        assert_eq!(snapshot.permanent_failures, 1);
        assert_eq!(snapshot.gap_total, 2);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::RetryExhausted],
            1
        );
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::PermanentPersistenceError],
            1
        );
        assert_eq!(snapshot.recent_gaps[0].attempt_count, 3);
        assert_eq!(
            snapshot.recent_gaps[0].error_category,
            Some(EvidenceErrorCategory::Execution)
        );
        assert_eq!(snapshot.recent_gaps[1].attempt_count, 1);
        assert_eq!(
            snapshot.recent_gaps[1].error_category,
            Some(EvidenceErrorCategory::Constraint)
        );
    }

    #[tokio::test]
    async fn retry_backoff_retains_in_flight_identity_and_exact_byte_budget() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-retry-budget.sqlite").await;
        let runtime = database.runtime();
        let persister = Arc::new(ScriptedPersister::new([
            PersistStep::Error(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SqliteBusy,
            }),
            PersistStep::Outcome(PersistOutcome::Inserted {
                request_record_id: 42,
                credit_account: None,
            }),
        ]));
        let sleeper = Arc::new(BlockingSleeper::new());
        let first = envelope(record("13000000-0000-4000-8000-000000000001"));
        let size = first.canonical_size_bytes();
        let config = writer_config(1, 1, 25, size);
        let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper.clone();
        let writer = EvidenceWriter::with_test_dependencies(
            runtime,
            config,
            persister_dependency,
            sleeper_dependency,
        );

        assert!(writer.admit_envelope(first).await.accepted());
        tokio::time::timeout(Duration::from_secs(1), sleeper.started.notified())
            .await
            .expect("retry backoff should start");
        let during_backoff = writer.snapshot();
        assert_eq!(during_backoff.in_flight, 1);
        assert_eq!(during_backoff.buffered_bytes, size);
        assert_eq!(during_backoff.retry_attempts, 1);
        assert!(matches!(
            writer
                .admit_envelope(envelope(record("13000000-0000-4000-8000-000000000002")))
                .await,
            EvidenceAdmissionResult::Gap {
                reason: EvidenceGapReason::BufferBudgetExhausted,
                ..
            }
        ));

        sleeper.release.notify_one();
        writer.close_and_drain().await;
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.inserted, 1);
        assert_eq!(snapshot.gap_total, 1);
        assert_eq!(snapshot.in_flight, 0);
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn persist_attempt_panic_is_contained_and_next_fifo_item_continues() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-attempt-panic.sqlite").await;
        let runtime = database.runtime();
        let persister = Arc::new(ScriptedPersister::new([
            PersistStep::Panic,
            PersistStep::Outcome(PersistOutcome::Inserted {
                request_record_id: 43,
                credit_account: None,
            }),
        ]));
        let sleeper = Arc::new(CapturingSleeper::default());
        let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
        let writer = EvidenceWriter::with_test_dependencies(
            runtime,
            EvidenceWriterConfig::default(),
            persister_dependency,
            sleeper_dependency,
        );

        assert!(writer.submit(record("14000000-0000-4000-8000-000000000001")));
        assert!(writer.submit(record("14000000-0000-4000-8000-000000000002")));
        writer.close_and_drain().await;

        assert_eq!(persister.calls(), 2);
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.lifecycle, EvidenceWriterLifecycle::Closed);
        assert_eq!(snapshot.inserted, 1);
        assert_eq!(snapshot.worker_panics, 1);
        assert_eq!(snapshot.gap_total, 1);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::WorkerPanicked],
            1
        );
        assert_eq!(snapshot.recent_gaps[0].attempt_count, 1);
        assert_eq!(snapshot.in_flight, 0);
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn conflict_kinds_are_first_writer_wins_and_each_complete_one_gap() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-conflict-gap.sqlite").await;
        let runtime = database.runtime();
        let persister = Arc::new(ScriptedPersister::new([
            PersistStep::Outcome(PersistOutcome::Conflict {
                existing_request_record_id: 44,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }),
            PersistStep::Outcome(PersistOutcome::Conflict {
                existing_request_record_id: 45,
                conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
            }),
        ]));
        let sleeper = Arc::new(CapturingSleeper::default());
        let persister_dependency: Arc<dyn EvidencePersister> = persister;
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
        let writer = EvidenceWriter::with_test_dependencies(
            runtime,
            EvidenceWriterConfig::default(),
            persister_dependency,
            sleeper_dependency,
        );

        assert!(writer.submit(record("15000000-0000-4000-8000-000000000001")));
        assert!(writer.submit(record("15000000-0000-4000-8000-000000000002")));
        writer.close_and_drain().await;

        let snapshot = writer.snapshot();
        assert_eq!(snapshot.conflicts, 2);
        assert_eq!(snapshot.gap_total, 2);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::ConflictingTerminal],
            1
        );
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::RecordWithoutReceipt],
            1
        );
    }

    #[tokio::test]
    async fn exact_duplicate_notifies_post_commit_sink_exactly_once() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-duplicate-notification.sqlite").await;
        let persister = Arc::new(ScriptedPersister::new([
            PersistStep::Outcome(PersistOutcome::Inserted {
                request_record_id: 46,
                credit_account: None,
            }),
            PersistStep::Outcome(PersistOutcome::AlreadyPersisted {
                request_record_id: 46,
            }),
        ]));
        let sleeper = Arc::new(CapturingSleeper::default());
        let sink = Arc::new(CapturingSink::default());
        let writer = EvidenceWriter::with_test_dependencies_and_sink(
            database.runtime(),
            EvidenceWriterConfig::default(),
            persister,
            sleeper,
            sink.clone(),
        );
        let duplicate = envelope(record("15000000-0000-4000-8000-000000000003"));

        assert!(writer.admit_envelope(duplicate.clone()).await.accepted());
        writer
            .flush()
            .await
            .expect("first persistence should flush");
        assert!(writer.admit_envelope(duplicate).await.accepted());
        writer.close_and_drain().await;

        let snapshot = writer.snapshot();
        assert_eq!(snapshot.inserted, 1);
        assert_eq!(snapshot.already_persisted, 1);
        assert_eq!(snapshot.gap_total, 0);
        let notifications = sink.0.lock().await;
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].request_record_id, 46);
    }

    #[tokio::test]
    async fn recent_gap_ring_is_bounded_without_changing_cumulative_counts() {
        let database = TestDatabase::new_sqlite_default("evidence-writer-gap-ring.sqlite").await;
        let writer = EvidenceWriter::new(database.runtime());
        writer.close_and_drain().await;

        for index in 0..140_u64 {
            assert!(!writer.submit(record(&format!("16000000-0000-4000-8000-{index:012x}"))));
        }
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.gap_total, 140);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::WriterNotAccepting],
            140
        );
        assert_eq!(snapshot.recent_gaps.len(), RECENT_EVIDENCE_GAP_LIMIT);
        assert_eq!(
            snapshot.recent_gaps[0].request_id.as_str(),
            "16000000-0000-4000-8000-00000000000c"
        );
        assert_eq!(
            snapshot.recent_gaps[RECENT_EVIDENCE_GAP_LIMIT - 1]
                .request_id
                .as_str(),
            "16000000-0000-4000-8000-00000000008b"
        );
    }

    #[tokio::test]
    async fn concurrent_flush_barriers_exclude_post_target_completions() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-flush-targets.sqlite").await;
        let persister = Arc::new(FirstCallBlockingPersister::new());
        let sleeper = Arc::new(CapturingSleeper::default());
        let sink = Arc::new(CapturingSink::default());
        let first = envelope(record("17000000-0000-4000-8000-000000000001"));
        let config = writer_config(1, 1, 25, first.canonical_size_bytes());
        let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
        let sink_dependency: Arc<dyn RequestRecordPersistedSink> = sink.clone();
        let writer = Arc::new(EvidenceWriter::with_test_dependencies_and_sink(
            database.runtime(),
            config,
            persister_dependency,
            sleeper_dependency,
            sink_dependency,
        ));

        assert!(writer.admit_envelope(first).await.accepted());
        persister.started.notified().await;
        let first_flush = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move {
                writer
                    .flush()
                    .await
                    .expect("first non-empty flush should report")
            })
        };
        wait_for_flush_barrier(&writer, 1).await;

        assert!(matches!(
            writer
                .admit_envelope(envelope(record("17000000-0000-4000-8000-000000000002")))
                .await,
            EvidenceAdmissionResult::Gap {
                reason: EvidenceGapReason::BufferBudgetExhausted,
                ..
            }
        ));
        let second_flush = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move {
                writer
                    .flush()
                    .await
                    .expect("second non-empty flush should report")
            })
        };
        wait_for_flush_barrier(&writer, 2).await;

        persister.release.notify_one();
        let first_report = first_flush.await.expect("first flush should join");
        let second_report = second_flush.await.expect("second flush should join");
        assert_eq!(first_report.target_sequence.get(), 1);
        assert_eq!(
            first_report.completed_sequence,
            Some(first_report.target_sequence)
        );
        assert_eq!(first_report.inserted, 1);
        assert_eq!(first_report.gaps, 0);
        assert_eq!(first_report.notification_completed, 1);
        assert_eq!(second_report.target_sequence.get(), 2);
        assert_eq!(
            second_report.completed_sequence,
            Some(second_report.target_sequence)
        );
        assert_eq!(second_report.inserted, 1);
        assert_eq!(second_report.gaps, 1);
        assert_eq!(second_report.notification_completed, 1);
        assert_eq!(sink.0.lock().await.len(), 1);
        assert_eq!(
            writer
                .snapshot()
                .last_flush_report
                .expect("latest flush report should be retained")
                .target_sequence
                .get(),
            2
        );

        let drain = writer.close_and_drain().await;
        assert_eq!(
            drain.target_sequence.and_then(|target| Some(target.get())),
            Some(2)
        );
        assert_eq!(drain.inserted, 1);
        assert_eq!(drain.gaps, 1);
    }

    #[tokio::test]
    async fn slow_metrics_never_blocks_evidence_and_queue_full_defers_to_reconciliation() {
        use crate::service::metrics::types::MetricsReconciliationParams;

        let database =
            TestDatabase::new_sqlite_default("evidence-writer-notification-queue.sqlite").await;
        let metrics = Arc::new(crate::service::metrics::MetricsService::new(
            database.runtime(),
            crate::config::MetricsConfig::default(),
        ));
        let sink = Arc::new(BlockingMetricsSink::new(Arc::clone(&metrics)));
        let sink_dependency: Arc<dyn RequestRecordPersistedSink> = sink.clone();
        let writer = EvidenceWriter::with_config_and_sink(
            database.runtime(),
            writer_config(1, 1, 25, 1024 * 1024),
            sink_dependency,
        );

        assert!(writer.submit(record("18000000-0000-4000-8000-000000000001")));
        sink.started.notified().await;
        assert!(writer.submit(record("18000000-0000-4000-8000-000000000002")));
        assert!(writer.submit(record("18000000-0000-4000-8000-000000000003")));
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot.inserted == 3 && snapshot.notification_deferred == 1
        })
        .await;
        let saturated = writer.snapshot();
        assert_eq!(saturated.in_flight, 0);
        assert_eq!(saturated.buffered_bytes, 0);
        assert_eq!(saturated.notification_pending, 2);
        assert_eq!(saturated.gap_total, 0);

        sink.release.notify_one();
        let report = writer
            .flush()
            .await
            .expect("notification flush should report");
        assert_eq!(report.inserted, 3);
        assert_eq!(report.gaps, 0);
        assert_eq!(report.notification_completed, 2);
        assert_eq!(report.notification_deferred, 1);
        assert_eq!(report.notification_failed, 0);
        assert_eq!(
            crate::database::metrics::count_ingested_request_record_markers(&database)
                .await
                .expect("marker count should query"),
            2
        );

        let reconciliation = metrics
            .reconcile_request_records(MetricsReconciliationParams {
                start_time: 1_699_999_999_000,
                end_time: 1_700_000_001_000,
                limit: 10,
                dry_run: false,
            })
            .await
            .expect("deferred notification should be recoverable by reconciliation");
        assert_eq!(reconciliation.ingested, 1);
        assert_eq!(reconciliation.failed, 0);
        assert_eq!(
            crate::database::metrics::count_ingested_request_record_markers(&database)
                .await
                .expect("marker count should query after reconciliation"),
            3
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn persisted_sink_fanout_preserves_order_and_isolates_errors_and_panics() {
        let seen = Arc::new(TokioMutex::new(Vec::new()));
        let sinks = [
            None,
            Some(TerminalSinkMode::Fail),
            Some(TerminalSinkMode::Panic),
            None,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, mode)| {
            Arc::new(OrderedFanoutSink {
                index,
                mode,
                seen: Arc::clone(&seen),
            }) as Arc<dyn RequestRecordPersistedSink>
        })
        .collect();
        let fanout = RequestRecordPersistedSinkFanout::new(sinks);
        assert_eq!(
            fanout
                .on_request_record_persisted(RequestRecordPersistedContext {
                    request_record_id: 1,
                    request_id: "75a50000-0000-4000-8000-000000000001".into(),
                    api_key_id: 2,
                    completed_at: 3,
                    credit_account: None,
                    final_error_stage: None,
                    response_visibility:
                        crate::schema::enum_def::ResponseVisibility::HeadersCommitted,
                })
                .await,
            Err(RequestRecordPersistedSinkError::IngestFailed)
        );
        assert_eq!(*seen.lock().await, vec![0, 1, 2, 3]);
    }

    #[tokio::test]
    async fn failing_and_panicking_notification_sinks_do_not_change_evidence_outcome() {
        for (index, mode) in [TerminalSinkMode::Fail, TerminalSinkMode::Panic]
            .into_iter()
            .enumerate()
        {
            let database = TestDatabase::new_sqlite_default(&format!(
                "evidence-writer-notification-terminal-{index}.sqlite"
            ))
            .await;
            let persister = Arc::new(ScriptedPersister::new([PersistStep::Outcome(
                PersistOutcome::Inserted {
                    request_record_id: 200 + index as i64,
                    credit_account: None,
                },
            )]));
            let sleeper = Arc::new(CapturingSleeper::default());
            let sink = Arc::new(TerminalSink(mode));
            let persister_dependency: Arc<dyn EvidencePersister> = persister;
            let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
            let sink_dependency: Arc<dyn RequestRecordPersistedSink> = sink;
            let writer = EvidenceWriter::with_test_dependencies_and_sink(
                database.runtime(),
                EvidenceWriterConfig::default(),
                persister_dependency,
                sleeper_dependency,
                sink_dependency,
            );

            assert!(writer.submit(record(&format!("19000000-0000-4000-8000-{index:012x}"))));
            let report = writer
                .flush()
                .await
                .expect("failed notification flush should still report");
            assert_eq!(report.inserted, 1);
            assert_eq!(report.gaps, 0);
            assert_eq!(report.notification_failed, 1);
            let snapshot = writer.snapshot();
            assert_eq!(snapshot.inserted, 1);
            assert_eq!(snapshot.gap_total, 0);
            assert_eq!(snapshot.notification_failed, 1);
            assert_eq!(snapshot.lifecycle, EvidenceWriterLifecycle::Open);
            writer.close_and_drain().await;
        }
    }

    #[tokio::test]
    async fn concurrent_close_calls_share_one_notification_aware_drain_report() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-concurrent-drain.sqlite").await;
        let persister = Arc::new(ScriptedPersister::new([PersistStep::Outcome(
            PersistOutcome::Inserted {
                request_record_id: 301,
                credit_account: None,
            },
        )]));
        let sleeper = Arc::new(CapturingSleeper::default());
        let sink = Arc::new(FirstCallBlockingSink::new());
        let persister_dependency: Arc<dyn EvidencePersister> = persister;
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
        let sink_dependency: Arc<dyn RequestRecordPersistedSink> = sink.clone();
        let writer = Arc::new(EvidenceWriter::with_test_dependencies_and_sink(
            database.runtime(),
            EvidenceWriterConfig::default(),
            persister_dependency,
            sleeper_dependency,
            sink_dependency,
        ));
        assert!(writer.submit(record("1a000000-0000-4000-8000-000000000001")));
        sink.started.notified().await;

        let first_close = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move { writer.close_and_drain().await })
        };
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot.lifecycle == EvidenceWriterLifecycle::Draining
        })
        .await;
        let second_close = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move { writer.close_and_drain().await })
        };
        tokio::task::yield_now().await;
        assert!(!first_close.is_finished());
        assert!(!second_close.is_finished());

        sink.release.notify_one();
        let first_report = first_close.await.expect("first drain should join");
        let second_report = second_close.await.expect("second drain should join");
        assert_eq!(first_report, second_report);
        assert_eq!(first_report.inserted, 1);
        assert_eq!(first_report.notification_completed, 1);
        assert_eq!(first_report.notification_deferred, 0);
        assert_eq!(first_report.notification_failed, 0);
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.lifecycle, EvidenceWriterLifecycle::Closed);
        assert_eq!(snapshot.last_drain_report, Some(first_report));
        assert_eq!(snapshot.notification_pending, 0);
    }

    #[tokio::test]
    async fn writer_inserts_once_flushes_and_notifies_only_after_commit() {
        let database = TestDatabase::new_sqlite_default("evidence-writer.sqlite").await;
        let sink = Arc::new(CapturingSink::default());
        let persisted_sink: Arc<dyn RequestRecordPersistedSink> = sink.clone();
        let writer = EvidenceWriter::with_config_and_sink(
            database.runtime(),
            EvidenceWriterConfig::default(),
            persisted_sink,
        );

        let envelope = full_diagnostic_envelope(record("2f1cc9e5-12f7-45eb-a020-71a0b742fef2"));
        assert!(writer.admit_envelope(envelope.clone()).await.accepted());
        let first_report = writer
            .flush()
            .await
            .expect("first RequestRecord flush should report");
        assert_eq!(first_report.inserted, 1);
        assert_eq!(first_report.notification_completed, 1);
        let events = sink.0.lock().await.clone();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].request_id, "2f1cc9e5-12f7-45eb-a020-71a0b742fef2");
        assert!(events[0].request_record_id > 0);

        assert!(writer.admit_envelope(envelope).await.accepted());
        let drain = writer.close_and_drain().await;
        assert_eq!(drain.inserted, 1);
        assert_eq!(drain.already_persisted, 1);
        assert_eq!(drain.notification_completed, 1);
        assert_eq!(sink.0.lock().await.len(), 1);
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.enqueued, 2);
        assert_eq!(snapshot.inserted, 1);
        assert_eq!(snapshot.already_persisted, 1);
        assert!(!writer.submit(record("3f1cc9e5-12f7-45eb-a020-71a0b742fef3")));
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.lifecycle, EvidenceWriterLifecycle::Closed);
        assert_eq!(snapshot.gap_total, 1);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::WriterNotAccepting],
            1
        );
    }

    #[tokio::test]
    async fn writer_drains_database_failure_without_retry_or_response_channel() {
        let database = TestDatabase::new_sqlite_default("evidence-writer-db-failure.sqlite").await;
        let runtime = database.runtime();
        let writer = EvidenceWriter::new(Arc::clone(&runtime));
        runtime.close_and_drain().await;

        assert!(writer.submit(record("4f1cc9e5-12f7-45eb-a020-71a0b742fef4")));
        writer.close_and_drain().await;
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.enqueued, 1);
        assert_eq!(snapshot.permanent_failures, 1);
        assert_eq!(snapshot.gap_total, 1);
        assert_eq!(snapshot.queue_depth, 0);
        assert_eq!(snapshot.in_flight, 0);
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn bounded_fifo_admission_waits_once_and_rejects_excess_waiters() {
        let performance_started = std::time::Instant::now();
        let database = TestDatabase::new_sqlite(
            "evidence-writer-full.sqlite",
            1,
            DatabaseIoConfig {
                max_waiters: 1,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 3,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let runtime = database.runtime();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let holder = {
            let runtime = Arc::clone(&runtime);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            tokio::spawn(async move {
                runtime
                    .run(DatabaseWorkload::Foreground, move |_connection| {
                        Box::pin(async move {
                            started.notify_one();
                            release.notified().await;
                            Ok::<(), PersistenceError>(())
                        })
                    })
                    .await
            })
        };
        started.notified().await;

        let writer = Arc::new(EvidenceWriter::with_config(
            Arc::clone(&runtime),
            writer_config(1, 1, 5_000, 1024 * 1024),
        ));
        assert!(
            writer
                .admit_envelope(envelope(record("70000000-0000-4000-8000-000000000000")))
                .await
                .accepted()
        );
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot.in_flight == 1 && runtime.snapshot().waiting == 1
        })
        .await;
        assert!(
            writer
                .admit_envelope(envelope(record("70000000-0000-4000-8000-000000000001")))
                .await
                .accepted()
        );
        let waiting = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move {
                writer
                    .admit_envelope(envelope(record("70000000-0000-4000-8000-000000000002")))
                    .await
            })
        };
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;
        assert!(matches!(
            writer
                .admit_envelope(envelope(record("70000000-0000-4000-8000-000000000003")))
                .await,
            EvidenceAdmissionResult::Gap {
                reason: EvidenceGapReason::AdmissionWaitersFull,
                ..
            }
        ));
        let saturated = writer.snapshot();
        assert_eq!(saturated.queue_depth, 1);
        assert_eq!(saturated.in_flight, 1);
        assert_eq!(saturated.admission_waiters, 1);
        assert_eq!(saturated.enqueued, 2);

        let heartbeat = Arc::new(Notify::new());
        let heartbeat_task = {
            let heartbeat = Arc::clone(&heartbeat);
            tokio::spawn(async move {
                for _ in 0..128 {
                    tokio::task::yield_now().await;
                }
                heartbeat.notify_one();
            })
        };
        tokio::time::timeout(Duration::from_secs(1), heartbeat.notified())
            .await
            .expect("Tokio heartbeat should advance while Evidence is fully saturated");
        heartbeat_task
            .await
            .expect("Tokio heartbeat task should join");

        release.notify_one();
        holder
            .await
            .expect("database holder should join")
            .expect("database holder should complete");
        assert!(
            waiting
                .await
                .expect("admission waiter should join")
                .accepted()
        );
        writer.close_and_drain().await;
        let drained = writer.snapshot();
        assert_eq!(drained.enqueued, 3);
        assert_eq!(drained.inserted, 3);
        assert_eq!(drained.gap_total, 1);
        assert_eq!(drained.queue_high_water, 1);
        assert_eq!(drained.in_flight_high_water, 1);
        assert_eq!(drained.admission_waiters_high_water, 1);
        assert_eq!(drained.queue_depth, 0);
        assert_eq!(drained.in_flight, 0);
        assert_eq!(drained.admission_waiters, 0);
        assert_eq!(drained.buffered_bytes, 0);
        assert!(drained.buffered_bytes_high_water <= drained.max_buffered_bytes);
        assert_eq!(drained.queue_capacity, 1);
        assert_eq!(drained.max_buffered_bytes, 1024 * 1024);
        eprintln!(
            "R7.6 performance: fixture=Evidence writer queue=1/inflight=1/waiter=1 with four admissions; elapsed_ms={}; query_count={}; peak_rss_kib={}",
            performance_started.elapsed().as_millis(),
            18,
            crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
        );
        let mut record_ids = Vec::new();
        for request_id in [
            "70000000-0000-4000-8000-000000000000",
            "70000000-0000-4000-8000-000000000001",
            "70000000-0000-4000-8000-000000000002",
        ] {
            record_ids.push(
                RequestRecordRepository::get_by_request_id(&database, request_id)
                    .await
                    .expect("FIFO RequestRecord should persist")
                    .internal_record_id(),
            );
        }
        assert!(record_ids.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[tokio::test(start_paused = true)]
    async fn admission_wait_timeout_is_deterministic_and_releases_all_budget() {
        let database = TestDatabase::new_sqlite(
            "evidence-writer-admission-timeout.sqlite",
            1,
            DatabaseIoConfig {
                max_waiters: 1,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 3,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let runtime = database.runtime();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let holder = {
            let runtime = Arc::clone(&runtime);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            tokio::spawn(async move {
                runtime
                    .run(DatabaseWorkload::Foreground, move |_connection| {
                        Box::pin(async move {
                            started.notify_one();
                            release.notified().await;
                            Ok::<(), PersistenceError>(())
                        })
                    })
                    .await
            })
        };
        started.notified().await;
        let writer = Arc::new(EvidenceWriter::with_config(
            Arc::clone(&runtime),
            writer_config(1, 1, 25, 1024 * 1024),
        ));
        assert!(writer.submit(record("71000000-0000-4000-8000-000000000000")));
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.in_flight == 1).await;
        assert!(writer.submit(record("71000000-0000-4000-8000-000000000001")));
        assert!(writer.submit(record("71000000-0000-4000-8000-000000000002")));
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;
        tokio::time::advance(Duration::from_millis(26)).await;
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot.admission_waiters == 0
                && snapshot
                    .gaps_by_reason
                    .get(&EvidenceGapReason::AdmissionTimeout)
                    == Some(&1)
        })
        .await;
        release.notify_one();
        holder.await.unwrap().unwrap();
        writer.close_and_drain().await;
        let snapshot = writer.snapshot();
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::AdmissionTimeout],
            1
        );
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn cancelled_admission_waiter_completes_one_gap_and_releases_reservation() {
        let database =
            TestDatabase::new_sqlite_default("evidence-writer-cancelled-waiter.sqlite").await;
        let persister = Arc::new(FirstCallBlockingPersister::new());
        let sleeper = Arc::new(CapturingSleeper::default());
        let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
        let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
        let writer = Arc::new(EvidenceWriter::with_test_dependencies(
            database.runtime(),
            writer_config(1, 1, 5_000, 1024 * 1024),
            persister_dependency,
            sleeper_dependency,
        ));
        assert!(writer.submit(record("71500000-0000-4000-8000-000000000000")));
        persister.started.notified().await;
        assert!(writer.submit(record("71500000-0000-4000-8000-000000000001")));
        let waiter = {
            let writer = Arc::clone(&writer);
            tokio::spawn(async move {
                writer
                    .admit_envelope(envelope(record("71500000-0000-4000-8000-000000000002")))
                    .await
            })
        };
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;
        waiter.abort();
        assert!(
            waiter
                .await
                .expect_err("aborted waiter should cancel")
                .is_cancelled()
        );
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot.admission_waiters == 0
                && snapshot
                    .gaps_by_reason
                    .get(&EvidenceGapReason::AdmissionTaskUnavailable)
                    == Some(&1)
        })
        .await;
        assert_eq!(writer.snapshot().gap_total, 1);
        persister.release.notify_one();
        writer.close_and_drain().await;
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.inserted, 2);
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn canonical_byte_budget_rejects_oversize_and_exhaustion_but_allows_large_envelope() {
        let first = envelope(record("72000000-0000-4000-8000-000000000000"));
        let second = envelope(record("72000000-0000-4000-8000-000000000001"));
        let budget = first
            .canonical_size_bytes()
            .max(second.canonical_size_bytes());
        let database = TestDatabase::new_sqlite(
            "evidence-writer-byte-budget.sqlite",
            1,
            DatabaseIoConfig {
                max_waiters: 2,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 3,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let runtime = database.runtime();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let holder = {
            let runtime = Arc::clone(&runtime);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            tokio::spawn(async move {
                runtime
                    .run(DatabaseWorkload::Foreground, move |_connection| {
                        Box::pin(async move {
                            started.notify_one();
                            release.notified().await;
                            Ok::<(), PersistenceError>(())
                        })
                    })
                    .await
            })
        };
        started.notified().await;
        let writer =
            EvidenceWriter::with_config(Arc::clone(&runtime), writer_config(1, 1, 25, budget));
        assert!(writer.admit_envelope(first).await.accepted());
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.in_flight == 1).await;
        assert!(matches!(
            writer.admit_envelope(second).await,
            EvidenceAdmissionResult::Gap {
                reason: EvidenceGapReason::BufferBudgetExhausted,
                ..
            }
        ));
        release.notify_one();
        holder.await.unwrap().unwrap();
        writer.close_and_drain().await;
        assert_eq!(writer.snapshot().buffered_bytes, 0);

        let oversize = envelope(record("72000000-0000-4000-8000-000000000002"));
        let oversize_writer = EvidenceWriter::with_config(
            Arc::clone(&runtime),
            writer_config(1, 1, 25, oversize.canonical_size_bytes() - 1),
        );
        assert!(matches!(
            oversize_writer.admit_envelope(oversize).await,
            EvidenceAdmissionResult::Gap {
                reason: EvidenceGapReason::EnvelopeExceedsBufferBudget,
                ..
            }
        ));
        oversize_writer.close_and_drain().await;

        let mut large_record = record("72000000-0000-4000-8000-000000000003");
        large_record.api_key.name = "正".repeat(100_000);
        let large = envelope(large_record);
        assert!(large.canonical_size_bytes() > 256 * 1024);
        let large_writer = EvidenceWriter::with_config(
            Arc::clone(&runtime),
            writer_config(1, 1, 25, large.canonical_size_bytes()),
        );
        assert!(large_writer.admit_envelope(large).await.accepted());
        large_writer.close_and_drain().await;
        let snapshot = large_writer.snapshot();
        assert_eq!(snapshot.inserted, 1);
        assert!(snapshot.buffered_bytes_high_water > 256 * 1024);
        assert_eq!(snapshot.buffered_bytes, 0);
    }

    #[tokio::test]
    async fn writer_triggers_request_record_metrics_marker_after_insert() {
        let database = TestDatabase::new_sqlite_default("evidence-writer-marker.sqlite").await;
        let metrics = Arc::new(crate::service::metrics::MetricsService::new(
            database.runtime(),
            crate::config::MetricsConfig::default(),
        ));
        let sink: Arc<dyn RequestRecordPersistedSink> = metrics;
        let writer = EvidenceWriter::with_config_and_sink(
            database.runtime(),
            EvidenceWriterConfig::default(),
            sink,
        );

        assert!(writer.submit(record("6f1cc9e5-12f7-45eb-a020-71a0b742fef6")));
        let report = writer.flush().await.expect("writer flush should report");
        assert_eq!(report.notification_completed, 1, "{report:?}");
        assert_eq!(
            crate::database::metrics::count_ingested_request_record_markers(&database)
                .await
                .expect("RequestRecord marker count should query"),
            1
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    #[ignore = "requires a destructive dedicated PostgreSQL 17 database"]
    async fn postgres_writer_concurrency_retry_recovery_and_metrics_contract() {
        use diesel::connection::SimpleConnection;

        const DATABASE_URL_ENV: &str = "CYDER_R42_POSTGRES_URL";
        const DATABASE_NAME: &str = "cyder_r42_migration_test";
        const DATABASE_USER: &str = "cyder_r42_test";
        const ADVISORY_LOCK_ID: i64 = 4_200_042;

        let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
            panic!("{DATABASE_URL_ENV} must point to the dedicated R4.2 PostgreSQL 17 database")
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            DATABASE_NAME,
            DATABASE_USER,
        );
        assert!(version.starts_with("170"));
        let database = TestDatabase::new_postgres(&database_url).await;
        assert_eq!(database.runtime().background_capacity(), 4);
        let metrics = Arc::new(crate::service::metrics::MetricsService::new(
            database.runtime(),
            crate::config::MetricsConfig::default(),
        ));
        let sink: Arc<dyn RequestRecordPersistedSink> = metrics;
        let writer = EvidenceWriter::with_config_and_sink(
            database.runtime(),
            EvidenceWriterConfig {
                retry_initial_backoff_ms: 1,
                retry_max_backoff_ms: 2,
                ..EvidenceWriterConfig::default()
            },
            sink,
        );

        let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
        assert!(writer.submit(record(request_id)));
        let first = writer.flush().await.expect("first PG flush should report");
        assert_eq!(first.inserted, 1);
        assert_eq!(first.retry_attempts, 0);
        let persisted = RequestRecordRepository::get_by_request_id(&database, request_id)
            .await
            .expect("PostgreSQL RequestRecord should persist");
        assert_eq!(persisted.request_id, request_id);

        let execute_ddl = |statement: &str| {
            let mut startup = database.startup_connection();
            let crate::database::startup::StartupDatabaseBackend::Postgres(connection) =
                startup.backend_mut()
            else {
                panic!("PostgreSQL writer test opened the wrong backend")
            };
            connection
                .batch_execute(statement)
                .expect("PostgreSQL writer fault fixture DDL should execute");
        };

        execute_ddl(
            "CREATE SEQUENCE evidence_serialization_once_seq;
             CREATE FUNCTION evidence_serialization_once() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
                 IF nextval('evidence_serialization_once_seq') = 1 THEN
                     RAISE EXCEPTION 'injected serialization retry' USING ERRCODE = '40001';
                 END IF;
                 RETURN NEW;
             END $$;
             CREATE TRIGGER evidence_serialization_once_trigger
                 BEFORE INSERT ON request_record
                 FOR EACH ROW EXECUTE FUNCTION evidence_serialization_once();",
        );
        let serialization_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef9";
        assert!(writer.submit(record(serialization_id)));
        let serialization = writer
            .flush()
            .await
            .expect("serialization recovery flush should report");
        assert_eq!(serialization.inserted, 2);
        assert_eq!(serialization.retry_attempts, 1);
        RequestRecordRepository::get_by_request_id(&database, serialization_id)
            .await
            .expect("real PostgreSQL serialization failure should recover");
        execute_ddl(
            "DROP TRIGGER evidence_serialization_once_trigger ON request_record;
             DROP FUNCTION evidence_serialization_once();
             DROP SEQUENCE evidence_serialization_once_seq;",
        );

        execute_ddl(
            "CREATE SEQUENCE evidence_disconnect_once_seq;
             CREATE FUNCTION evidence_disconnect_once() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
                 IF nextval('evidence_disconnect_once_seq') = 1 THEN
                     PERFORM pg_terminate_backend(pg_backend_pid());
                 END IF;
                 RETURN NEW;
             END $$;
             CREATE TRIGGER evidence_disconnect_once_trigger
                 BEFORE INSERT ON request_record
                 FOR EACH ROW EXECUTE FUNCTION evidence_disconnect_once();",
        );
        let disconnect_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fefa";
        assert!(writer.submit(record(disconnect_id)));
        let disconnect = writer
            .flush()
            .await
            .expect("connection recovery flush should report");
        assert_eq!(disconnect.inserted, 3);
        assert_eq!(disconnect.retry_attempts, 2);
        RequestRecordRepository::get_by_request_id(&database, disconnect_id)
            .await
            .expect("terminated PostgreSQL connection should recover on retry");
        execute_ddl(
            "DROP TRIGGER evidence_disconnect_once_trigger ON request_record;
             DROP FUNCTION evidence_disconnect_once();
             DROP SEQUENCE evidence_disconnect_once_seq;",
        );

        execute_ddl(&format!(
            "CREATE FUNCTION evidence_advisory_gate() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
                 PERFORM pg_advisory_xact_lock({ADVISORY_LOCK_ID});
                 RETURN NEW;
             END $$;
             CREATE TRIGGER evidence_advisory_gate_trigger
                 BEFORE INSERT ON request_record
                 FOR EACH ROW EXECUTE FUNCTION evidence_advisory_gate();"
        ));
        let advisory_lock =
            TestPostgresAdvisoryLock::acquire(database_url.clone(), ADVISORY_LOCK_ID).await;

        for suffix in 0..5 {
            assert!(writer.submit(record(&format!(
                "8f1cc9e5-12f7-45eb-a020-71a0b742ff{suffix:02x}"
            ))));
        }
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot.in_flight == 4 && snapshot.queue_depth == 1
        })
        .await;
        let saturated = writer.snapshot();
        assert_eq!(saturated.in_flight_high_water, 4);
        assert_eq!(saturated.queue_depth, 1);
        assert!(saturated.buffered_bytes > 0);
        assert!(saturated.buffered_bytes <= saturated.max_buffered_bytes);

        advisory_lock.release().await;
        let concurrent = writer
            .flush()
            .await
            .expect("concurrent PostgreSQL flush should report");
        assert_eq!(concurrent.inserted, 8);
        assert_eq!(concurrent.retry_attempts, 2);

        execute_ddl(
            "DROP TRIGGER evidence_advisory_gate_trigger ON request_record;
             DROP FUNCTION evidence_advisory_gate();",
        );
        assert_eq!(
            crate::database::metrics::count_ingested_request_record_markers(&database)
                .await
                .expect("PostgreSQL RequestRecord marker count should query"),
            8
        );
        let report = writer.close_and_drain().await;
        assert_eq!(report.inserted, 8);
        assert_eq!(report.gaps, 0);
        assert_eq!(report.notification_completed, 8);
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.inserted, 8);
        assert_eq!(snapshot.retry_attempts, 2);
        assert_eq!(snapshot.gap_total, 0);
        assert_eq!(snapshot.in_flight_high_water, 4);
        assert!(snapshot.last_recovery_at.is_some());
        assert_eq!(snapshot.queue_depth, 0);
        assert_eq!(snapshot.in_flight, 0);
        assert_eq!(snapshot.buffered_bytes, 0);
    }
}
