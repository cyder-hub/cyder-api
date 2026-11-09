use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures::FutureExt;
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::service::performance_log::StageTiming;
use crate::{
    config::EvidenceWriterConfig,
    service::{
        artifact::ArtifactOwnershipGuard,
        lifecycle::{TaskFailureCategory, TaskReporter, TaskTerminalGuard},
    },
};
use cyder_database::runtime::{DatabaseBackendKind, DatabaseRuntime};

use super::{
    EvidenceDrainReport, EvidenceErrorCategory, EvidenceFlushReport, EvidenceGapReason,
    EvidenceGapSample, EvidenceSubmissionOutcome, EvidenceWriterLifecycle, EvidenceWriterSnapshot,
    RECENT_EVIDENCE_GAP_LIMIT, RequestCompletionNotifier, RequestCompletionPersistence,
    RequestRecordId, SubmissionSequence,
};

mod admission;
mod barrier;
mod dispatcher;
#[cfg(test)]
mod native_tests;
mod persistence;
mod state;
#[cfg(test)]
mod tests;

use admission::{AdmissionWaiterGuard, ByteReservation, PendingAdmission, SubmissionResources};
use barrier::{BarrierTotals, FlushBarrierState};
pub(crate) use cyder_database::terminal::TerminalRequestInput;
use dispatcher::{BufferedSubmission, SubmissionPhase, run_dispatcher, supervise_dispatcher};
use persistence::{
    EvidencePersister, RepositoryEvidencePersister, RetrySleeper, TokioRetrySleeper,
    process_submission,
};
use state::{EvidenceLogThrottle, WriterRuntimeState, WriterShared};

pub(crate) use admission::{EvidenceAdmissionResult, EvidenceReservation, EvidenceSubmission};
/// Bounded, process-local ingress for immutable terminal Evidence Envelopes.
///
/// Once admitted, an input retains its payload byte reservation; native inputs
/// include transient pricing/usage allocations as well as the persisted rows
/// through queueing and persistence. This is not a durable queue: process abort,
/// SIGKILL, power loss, or host loss can still lose an in-memory tail.
pub(crate) struct EvidenceWriter {
    preparation: tokio::sync::Mutex<()>,
    sender: Mutex<Option<mpsc::Sender<BufferedSubmission>>>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    persistence_terminal_guard: Option<TaskTerminalGuard>,
    admission_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    waiter_slots: Arc<Semaphore>,
    drain_overdue_after: Duration,
    shared: Arc<WriterShared>,
    id_generator: Arc<cyder_domain::id::IdGenerator>,
    #[cfg(test)]
    native_capture: Mutex<Option<mpsc::Sender<super::terminal::TerminalRequestInput>>>,
    #[cfg(test)]
    transform_collection_failure: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Debug)]
pub(crate) struct EvidenceTaskReporters {
    pub(crate) persistence: TaskReporter,
}

impl EvidenceWriter {
    #[cfg(test)]
    pub(crate) fn inject_transform_collection_failure_for_test(&self, enabled: bool) {
        self.transform_collection_failure
            .store(enabled, std::sync::atomic::Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn transform_collection_failure_for_test(&self) -> bool {
        self.transform_collection_failure
            .load(std::sync::atomic::Ordering::Acquire)
    }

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
            performance: None,
        });
        let sleeper: Arc<dyn RetrySleeper> = Arc::new(TokioRetrySleeper);
        Self::with_dependencies(database, config, persister, sleeper, None, None)
    }

    pub(crate) fn with_config_and_task_reporters(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        task_reporters: EvidenceTaskReporters,
        performance: Arc<crate::service::performance_log::PerformanceLog>,
    ) -> Self {
        let persister: Arc<dyn EvidencePersister> = Arc::new(RepositoryEvidencePersister {
            database: Arc::clone(&database),
            performance: Some(Arc::clone(&performance)),
        });
        let sleeper: Arc<dyn RetrySleeper> = Arc::new(TokioRetrySleeper);
        Self::with_dependencies(
            database,
            config,
            persister,
            sleeper,
            Some(task_reporters),
            Some(performance),
        )
    }

    fn with_dependencies(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
        task_reporters: Option<EvidenceTaskReporters>,
        performance: Option<Arc<crate::service::performance_log::PerformanceLog>>,
    ) -> Self {
        config
            .validate()
            .expect("validated EvidenceWriterConfig should construct writer");
        let (sender, receiver) = mpsc::channel::<BufferedSubmission>(config.queue_capacity);
        let shared = Arc::new(WriterShared {
            #[cfg(test)]
            persistence_gate: Mutex::new(None),
            performance,
            config: config.clone(),
            state: Mutex::new(WriterRuntimeState::default()),
            log_throttle: Mutex::new(EvidenceLogThrottle::default()),
            changed: tokio::sync::Notify::new(),
            persistence_task_reporter: task_reporters
                .as_ref()
                .map(|reporters| reporters.persistence.clone()),
        });
        let drain_overdue_after = database.operation_deadline();
        let concurrency =
            persistence_concurrency(database.backend(), database.background_capacity());
        let worker_shared = Arc::clone(&shared);
        let persistence_terminal_guard = task_reporters
            .as_ref()
            .map(|reporters| reporters.persistence.terminal_guard());
        let worker = tokio::spawn(supervise_dispatcher(
            run_dispatcher(
                receiver,
                persister,
                sleeper,
                Arc::clone(&worker_shared),
                concurrency,
            ),
            worker_shared,
            task_reporters
                .as_ref()
                .map(|reporters| reporters.persistence.clone()),
        ));
        Self {
            preparation: tokio::sync::Mutex::new(()),
            sender: Mutex::new(Some(sender)),
            worker: Mutex::new(Some(worker)),
            persistence_terminal_guard,
            admission_tasks: Mutex::new(Vec::new()),
            waiter_slots: Arc::new(Semaphore::new(config.max_admission_waiters)),
            drain_overdue_after,
            shared,
            id_generator: Arc::clone(database.id_generator()),
            #[cfg(test)]
            native_capture: Mutex::new(None),
            #[cfg(test)]
            transform_collection_failure: std::sync::atomic::AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    fn with_test_dependencies(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
    ) -> Self {
        Self::with_dependencies(database, config, persister, sleeper, None, None)
    }

    /// Observe prepared inputs before persistence; receiving never means committed.
    #[cfg(test)]
    pub(crate) fn capture_native_inputs_for_test(
        &self,
        capacity: usize,
    ) -> mpsc::Receiver<super::terminal::TerminalRequestInput> {
        assert!((1..=16).contains(&capacity));
        let (sender, receiver) = mpsc::channel(capacity);
        let mut slot = self.native_capture.lock().expect("native capture lock");
        assert!(slot.is_none(), "one native test capture sink per Writer");
        *slot = Some(sender);
        receiver
    }
    #[cfg(test)]
    pub(crate) fn capture_native_input_for_test(
        &self,
        input: &super::terminal::TerminalRequestInput,
    ) {
        if let Some(sender) = self
            .native_capture
            .lock()
            .expect("native capture lock")
            .as_ref()
        {
            sender
                .try_send(input.clone())
                .expect("native test capture budget/receiver");
        }
    }

    pub(crate) fn snapshot(&self) -> EvidenceWriterSnapshot {
        self.shared.snapshot()
    }

    pub(crate) async fn prepare_input(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.preparation.lock().await
    }

    pub(crate) fn record_stage(
        &self,
        request_id: &str,
        stage: crate::service::performance_log::Stage,
        started: Instant,
        outcome: crate::service::performance_log::Outcome,
    ) {
        self.shared
            .record_stage(request_id, stage, started, outcome);
    }

    #[cfg(test)]
    pub(crate) fn hold_persistence_for_test(&self) -> Arc<Semaphore> {
        let gate = Arc::new(Semaphore::new(0));
        *self
            .shared
            .persistence_gate
            .lock()
            .expect("persistence test gate lock") = Some(Arc::clone(&gate));
        gate
    }

    pub(crate) fn can_dispatch(&self) -> bool {
        let state = self
            .shared
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.reservations_open
            && state.lifecycle == EvidenceWriterLifecycle::Open
            && state.permanent_failures == 0
            && state.retry_exhausted == 0
            && state.worker_panics == 0
    }

    pub(crate) const fn drain_overdue_after(&self) -> Duration {
        self.drain_overdue_after
    }

    fn next_sequence(&self) -> SubmissionSequence {
        self.shared.next_sequence()
    }

    pub(crate) fn allocate_submission_sequence(&self) -> SubmissionSequence {
        self.next_sequence()
    }

    pub(crate) fn allocate_record_id(&self) -> i64 {
        self.id_generator.generate_id()
    }

    pub(crate) async fn admit_submission(
        &self,
        submission: EvidenceSubmission,
    ) -> EvidenceAdmissionResult {
        self.admit(submission.sequence, submission.input, submission.resources)
            .await
    }

    pub(crate) async fn reserve_request(
        &self,
        finalizer: tokio::sync::OwnedSemaphorePermit,
    ) -> Result<EvidenceReservation, EvidenceGapReason> {
        if !self.can_dispatch() {
            return Err(EvidenceGapReason::WriterNotAccepting);
        }
        let sender = self
            .sender_clone()
            .ok_or(EvidenceGapReason::WriterNotAccepting)?;
        let queue = match sender.clone().try_reserve_owned() {
            Ok(permit) => permit,
            Err(mpsc::error::TrySendError::Closed(_)) => {
                return Err(EvidenceGapReason::WriterNotAccepting);
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                let permit = Arc::clone(&self.waiter_slots)
                    .try_acquire_owned()
                    .map_err(|_| EvidenceGapReason::AdmissionWaitersFull)?;
                let _waiter = AdmissionWaiterGuard::new(Arc::clone(&self.shared), permit);
                tokio::time::timeout(
                    Duration::from_millis(self.shared.config.admission_wait_timeout_ms),
                    sender.reserve_owned(),
                )
                .await
                .map_err(|_| EvidenceGapReason::AdmissionTimeout)?
                .map_err(|_| EvidenceGapReason::WriterNotAccepting)?
            }
        };
        {
            let mut state = self
                .shared
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            if !state.reservations_open
                || state.lifecycle != EvidenceWriterLifecycle::Open
                || state.permanent_failures != 0
                || state.retry_exhausted != 0
                || state.worker_panics != 0
            {
                return Err(EvidenceGapReason::WriterNotAccepting);
            }
            state.reservations_active += 1;
        }
        let (completion, _) = tokio::sync::watch::channel(None);
        Ok(EvidenceReservation {
            shared: Arc::clone(&self.shared),
            queue: Some(queue),
            _finalizer: finalizer,
            completion,
            timings: Vec::new(),
        })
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

    #[cfg(test)]
    pub(crate) async fn admit_input(&self, input: TerminalRequestInput) -> EvidenceAdmissionResult {
        let submission = EvidenceSubmission::new(self.next_sequence(), input);
        self.admit_submission(submission).await
    }

    async fn admit(
        &self,
        sequence: SubmissionSequence,
        input: TerminalRequestInput,
        mut resources: SubmissionResources,
    ) -> EvidenceAdmissionResult {
        let request_id = input.terminal().input().record.request_id.clone();
        let bytes = input
            .buffered_size_bytes()
            .map_err(|_| EvidenceGapReason::EnvelopeExceedsBufferBudget);
        let byte_started = Instant::now();
        let reserved = resources.reservation.is_some();
        let byte_result = if reserved {
            match bytes {
                Ok(bytes) => self.wait_for_bytes(bytes).await,
                Err(reason) => Err(reason),
            }
        } else {
            bytes.and_then(|bytes| self.shared.reserve_bytes(bytes))
        };
        if reserved && byte_result.is_err() {
            self.record_stage(
                request_id.as_str(),
                crate::service::performance_log::Stage::WriterByteWait,
                byte_started,
                if byte_result.is_ok() {
                    crate::service::performance_log::Outcome::Success
                } else {
                    crate::service::performance_log::Outcome::Failure
                },
            );
        }
        resources.timings.push(StageTiming::elapsed(
            crate::service::performance_log::Stage::WriterByteWait,
            byte_started,
        ));
        let reservation = match byte_result {
            Ok(reservation) => reservation,
            Err(reason) => {
                resources.complete_receipt(RequestCompletionPersistence::Failed {
                    reason,
                    error_category: None,
                });
                return self.admission_gap(sequence, &request_id, reason);
            }
        };
        if let Some(permit) = resources.reservation.as_mut().and_then(|r| r.queue.take()) {
            self.enqueue(
                permit,
                PendingAdmission::new(
                    sequence,
                    input,
                    resources,
                    reservation,
                    Arc::clone(&self.shared),
                ),
            );
            return EvidenceAdmissionResult::Accepted(sequence);
        }
        let pending = PendingAdmission::new(
            sequence,
            input,
            resources,
            reservation,
            Arc::clone(&self.shared),
        );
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

    async fn wait_for_bytes(&self, bytes: usize) -> Result<ByteReservation, EvidenceGapReason> {
        let wait = async {
            loop {
                let changed = self.shared.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                match self.shared.reserve_bytes(bytes) {
                    Err(EvidenceGapReason::BufferBudgetExhausted) => changed.await,
                    result => return result,
                }
            }
        };
        tokio::time::timeout(self.drain_overdue_after, wait)
            .await
            .unwrap_or(Err(EvidenceGapReason::AdmissionTimeout))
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
            admission_waiters_high_water: barrier.admission_waiters_high_water,
            elapsed_ms: duration_millis(started_at.elapsed()),
        };
        self.shared.set_last_flush_report(report.clone());
        Some(report)
    }

    #[cfg(test)]
    pub(crate) async fn close_and_drain(&self) -> super::EvidenceDrainReport {
        self.close_and_drain_until(tokio::time::Instant::now() + self.drain_overdue_after)
            .await
    }

    pub(crate) async fn close_and_drain_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> super::EvidenceDrainReport {
        if let Some(guard) = self.persistence_terminal_guard.as_ref() {
            guard.request_stop();
        }
        let started_at = Instant::now();
        self.shared
            .state
            .lock()
            .expect("evidence writer state lock poisoned")
            .reservations_open = false;
        let pending = async {
            loop {
                let changed = self.shared.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if self
                    .shared
                    .state
                    .lock()
                    .expect("evidence writer state lock poisoned")
                    .reservations_active
                    == 0
                {
                    break;
                }
                changed.await;
            }
            self.wait_for_finalizations().await;
        };
        let mut timed_out = tokio::time::timeout_at(deadline, pending).await.is_err();
        let mut aborted = 0_usize;
        let mut unfinished_handles = 0_usize;
        let (owns_drain, barrier) = self.shared.begin_drain();
        if !owns_drain {
            loop {
                let changed = self.shared.changed.notified();
                if let Some(report) = self.snapshot().last_drain_report {
                    return report;
                }
                if tokio::time::timeout_at(deadline, changed).await.is_err() {
                    return self.incomplete_drain_report(
                        None,
                        started_at,
                        0,
                        self.snapshot().queue_depth
                            + self.snapshot().in_flight
                            + self.snapshot().admission_waiters
                            + self.snapshot().finalizations_active,
                    );
                }
            }
        }
        crate::info_event!("persistence.request_record_drain_started");

        let target_sequence = barrier.as_ref().map(|(target, _)| *target);

        let admission_tasks = {
            let mut tasks = self
                .admission_tasks
                .lock()
                .expect("evidence admission task registry lock poisoned");
            std::mem::take(&mut *tasks)
        };
        let mut retained_admission_tasks = Vec::new();
        let mut admission_tasks = admission_tasks.into_iter();
        while let Some(mut task) = admission_tasks.next() {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                task.abort();
                aborted = aborted.saturating_add(1);
                unfinished_handles = unfinished_handles.saturating_add(1);
                retained_admission_tasks.push(task);
                for task in admission_tasks {
                    task.abort();
                    aborted = aborted.saturating_add(1);
                    unfinished_handles = unfinished_handles.saturating_add(1);
                    retained_admission_tasks.push(task);
                }
                timed_out = true;
                break;
            }
        }
        self.admission_tasks
            .lock()
            .expect("evidence admission task registry lock poisoned")
            .extend(retained_admission_tasks);
        while !timed_out {
            let changed = self.shared.changed.notified();
            if self.snapshot().admission_waiters == 0 {
                break;
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                timed_out = true;
                break;
            }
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
            let result = match tokio::time::timeout_at(deadline, &mut worker).await {
                Ok(result) => Some(result),
                Err(_) => {
                    crate::warn_event!(
                        "persistence.request_record_drain_overdue",
                        pending = self.snapshot().queue_depth,
                        in_flight = self.snapshot().in_flight,
                        unfinished = self.snapshot().queue_depth + self.snapshot().in_flight,
                    );
                    worker.abort();
                    aborted = aborted.saturating_add(1);
                    unfinished_handles = unfinished_handles.saturating_add(1);
                    timed_out = true;
                    None
                }
            };
            let unsupervised_join_failure = result.as_ref().is_some_and(Result::is_err)
                && self
                    .persistence_terminal_guard
                    .as_ref()
                    .is_none_or(|guard| !guard.stop_requested());
            if unsupervised_join_failure {
                self.shared.transition_to_failed();
            }
            if let Some(terminal_guard) = self.persistence_terminal_guard.as_ref() {
                if unsupervised_join_failure {
                    terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
                } else if result.is_some() {
                    terminal_guard.report_stopped();
                }
            }
            let retain_worker = result.is_none();
            if let Some(Err(error)) = result {
                crate::error_event!(
                    "persistence.request_record_worker_join_failed",
                    panicked = error.is_panic(),
                    cancelled = error.is_cancelled(),
                );
            }
            if retain_worker {
                self.worker
                    .lock()
                    .expect("evidence writer worker lock poisoned")
                    .replace(worker);
            }
        }

        let (completed_sequence, totals) = match barrier {
            Some((_target, receiver)) if !timed_out => {
                match tokio::time::timeout_at(deadline, receiver).await {
                    Ok(Ok(barrier)) => (Some(barrier.completed_sequence), barrier.totals),
                    Ok(Err(_)) | Err(_) => {
                        timed_out = true;
                        self.shared.drain_progress()
                    }
                }
            }
            Some(_) => self.shared.drain_progress(),
            None => (None, BarrierTotals::default()),
        };
        let snapshot = self.snapshot();
        let unfinished = snapshot
            .queue_depth
            .saturating_add(snapshot.in_flight)
            .saturating_add(snapshot.admission_waiters)
            .saturating_add(snapshot.finalizations_active)
            .saturating_add(unfinished_handles);
        let unfinished = unfinished.max(
            self.shared
                .state
                .lock()
                .expect("evidence writer state lock poisoned")
                .reservations_active,
        );
        let report = super::EvidenceDrainReport {
            target_sequence,
            completed_sequence,
            inserted: totals.inserted,
            already_persisted: totals.already_persisted,
            conflicts: totals.conflicts,
            gaps: totals.gaps,
            elapsed_ms: duration_millis(started_at.elapsed()),
            completed: !timed_out && unfinished == 0,
            completed_count: usize::from(!timed_out && unfinished == 0),
            timed_out,
            aborted,
            unfinished,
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
            elapsed_ms = report.elapsed_ms,
        );
        report
    }

    fn incomplete_drain_report(
        &self,
        target_sequence: Option<SubmissionSequence>,
        started_at: Instant,
        aborted: usize,
        unfinished: usize,
    ) -> super::EvidenceDrainReport {
        let (completed_sequence, totals) = self.shared.drain_progress();
        super::EvidenceDrainReport {
            target_sequence,
            completed_sequence,
            inserted: totals.inserted,
            already_persisted: totals.already_persisted,
            conflicts: totals.conflicts,
            gaps: totals.gaps,
            elapsed_ms: duration_millis(started_at.elapsed()),
            completed: false,
            completed_count: 0,
            timed_out: true,
            aborted,
            unfinished,
        }
    }
}

fn persistence_concurrency(backend: DatabaseBackendKind, background_capacity: usize) -> usize {
    match backend {
        DatabaseBackendKind::Sqlite => 1,
        DatabaseBackendKind::Postgres => background_capacity.clamp(1, 4),
    }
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
