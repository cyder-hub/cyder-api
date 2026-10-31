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
    service::{
        artifact::ArtifactOwnershipGuard,
        lifecycle::{TaskFailureCategory, TaskReporter, TaskTerminalGuard},
        runtime::credit::CreditRuntimeLease,
    },
};
use cyder_database::runtime::{DatabaseBackendKind, DatabaseRuntime};
#[cfg(test)]
use cyder_database::{
    credit_account::CreditAccountSnapshot,
    terminal_v17::{TerminalStoreV17, TerminalStoreV17Error},
    terminal_v18::{TerminalStoreV18, TerminalStoreV18Error},
    terminal_v19::{TerminalStoreV19, TerminalStoreV19Error},
    terminal_v20::{TerminalStoreV20, TerminalStoreV20Error},
    terminal_v21::{TerminalStoreV21, TerminalStoreV21Error},
    user::{UserAccountSnapshot, UserRepository},
};

use super::{
    EvidenceDrainReport, EvidenceErrorCategory, EvidenceFlushReport, EvidenceGapReason,
    EvidenceGapSample, EvidenceSubmissionOutcome, EvidenceWriterLifecycle, EvidenceWriterSnapshot,
    RECENT_EVIDENCE_GAP_LIMIT, RequestCompletionNotifier, RequestCompletionPersistence,
    RequestRecordId, SubmissionSequence,
};

mod admission;
mod barrier;
mod dispatcher;
mod input;
#[cfg(test)]
mod native_v23_tests;
mod persistence;
mod sink;
mod state;
#[cfg(test)]
mod tests;

use admission::{AdmissionWaiterGuard, ByteReservation, PendingAdmission, SubmissionResources};
use barrier::{BarrierTotals, FlushBarrierState};
use dispatcher::{BufferedSubmission, SubmissionPhase, run_dispatcher, supervise_dispatcher};
pub(crate) use input::TerminalRequestInput;
#[cfg(test)]
use persistence::retry_delay;
use persistence::{
    EvidencePersister, RepositoryEvidencePersister, RetrySleeper, TerminalPersistOutcome,
    TerminalPersistenceError, TokioRetrySleeper, process_submission,
};
use sink::{
    NotificationOutcome, PostCommitNotification, dispatch_post_commit_notification,
    run_notification_worker,
};
#[cfg(test)]
use state::{EVIDENCE_FAILURE_LOG_WINDOW_MS, FailureLogDecision};
use state::{EvidenceLogThrottle, WriterRuntimeState, WriterShared};

pub(crate) use admission::{EvidenceAdmissionResult, EvidenceSubmission};
#[cfg(test)]
pub(crate) use sink::TestRequestRecordPersistedSinkHub;
pub(crate) use sink::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};

/// Bounded, process-local ingress for immutable terminal Evidence Envelopes.
///
/// Once admitted, an input retains its payload byte reservation; native inputs
/// include transient pricing/usage allocations as well as the persisted rows
/// through queueing and persistence. This is not a durable queue: process abort,
/// SIGKILL, power loss, or host loss can still lose an in-memory tail.
pub(crate) struct EvidenceWriter {
    sender: Mutex<Option<mpsc::Sender<BufferedSubmission>>>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    notification_sender: Mutex<Option<mpsc::Sender<PostCommitNotification>>>,
    notification_worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    persistence_terminal_guard: Option<TaskTerminalGuard>,
    post_commit_terminal_guard: Option<TaskTerminalGuard>,
    admission_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    waiter_slots: Arc<Semaphore>,
    drain_overdue_after: Duration,
    shared: Arc<WriterShared>,
    id_generator: Arc<cyder_domain::id::IdGenerator>,
    #[cfg(test)]
    native_capture: Mutex<Option<mpsc::Sender<super::terminal_v24::NativeTerminalInputV24>>>,
    #[cfg(test)]
    transform_collection_failure: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Debug)]
pub(crate) struct EvidenceTaskReporters {
    pub(crate) persistence: TaskReporter,
    pub(crate) post_commit: TaskReporter,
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

    #[cfg(test)]
    pub(crate) fn with_config_and_sink(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        sink: Arc<dyn RequestRecordPersistedSink>,
    ) -> Self {
        let persister: Arc<dyn EvidencePersister> = Arc::new(RepositoryEvidencePersister {
            database: Arc::clone(&database),
            performance: None,
        });
        let sleeper: Arc<dyn RetrySleeper> = Arc::new(TokioRetrySleeper);
        Self::with_dependencies(database, config, persister, sleeper, Some(sink), None)
    }

    pub(crate) fn with_config_sink_and_task_reporters(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        sink: Arc<dyn RequestRecordPersistedSink>,
        task_reporters: EvidenceTaskReporters,
        performance: Arc<crate::service::performance_log::PerformanceLog>,
    ) -> Self {
        let persister: Arc<dyn EvidencePersister> = Arc::new(RepositoryEvidencePersister {
            database: Arc::clone(&database),
            performance: Some(performance),
        });
        let sleeper: Arc<dyn RetrySleeper> = Arc::new(TokioRetrySleeper);
        Self::with_dependencies(
            database,
            config,
            persister,
            sleeper,
            Some(sink),
            Some(task_reporters),
        )
    }

    fn with_dependencies(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
        sink: Option<Arc<dyn RequestRecordPersistedSink>>,
        task_reporters: Option<EvidenceTaskReporters>,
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
            persistence_task_reporter: task_reporters
                .as_ref()
                .map(|reporters| reporters.persistence.clone()),
            post_commit_task_reporter: task_reporters
                .as_ref()
                .map(|reporters| reporters.post_commit.clone()),
        });
        let drain_overdue_after = database.operation_deadline();
        let concurrency =
            persistence_concurrency(database.backend(), database.background_capacity());
        let worker_shared = Arc::clone(&shared);
        let worker_notification_sender = notification_sender.clone();
        let persistence_terminal_guard = task_reporters
            .as_ref()
            .map(|reporters| reporters.persistence.terminal_guard());
        let post_commit_terminal_guard = task_reporters
            .as_ref()
            .map(|reporters| reporters.post_commit.terminal_guard());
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
            task_reporters
                .as_ref()
                .map(|reporters| reporters.persistence.clone()),
        ));
        let notification_worker = tokio::spawn(sink::supervise_notification_worker(
            run_notification_worker(notification_receiver, sink, Arc::clone(&shared)),
            task_reporters
                .as_ref()
                .map(|reporters| reporters.post_commit.clone()),
        ));
        Self {
            sender: Mutex::new(Some(sender)),
            worker: Mutex::new(Some(worker)),
            notification_sender: Mutex::new(Some(notification_sender)),
            notification_worker: Mutex::new(Some(notification_worker)),
            persistence_terminal_guard,
            post_commit_terminal_guard,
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

    #[cfg(test)]
    fn with_test_dependencies_and_sink(
        database: Arc<DatabaseRuntime>,
        config: EvidenceWriterConfig,
        persister: Arc<dyn EvidencePersister>,
        sleeper: Arc<dyn RetrySleeper>,
        sink: Arc<dyn RequestRecordPersistedSink>,
    ) -> Self {
        Self::with_dependencies(database, config, persister, sleeper, Some(sink), None)
    }

    /// Observe prepared inputs before persistence; receiving never means committed.
    #[cfg(test)]
    pub(crate) fn capture_native_inputs_for_test(
        &self,
        capacity: usize,
    ) -> mpsc::Receiver<super::terminal_v24::NativeTerminalInputV24> {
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
        input: &super::terminal_v24::NativeTerminalInputV24,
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

    pub(crate) const fn drain_overdue_after(&self) -> Duration {
        self.drain_overdue_after
    }

    #[cfg(test)]
    async fn abort_persistence_worker_for_test(&self) {
        let worker = self
            .worker
            .lock()
            .expect("evidence writer worker lock poisoned")
            .take();
        if let Some(worker) = worker {
            worker.abort();
            let result = worker.await;
            assert!(result.is_err(), "aborted worker should fail its Join");
            self.shared.transition_to_failed();
            if let Some(terminal_guard) = self.persistence_terminal_guard.as_ref() {
                terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
            }
        }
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
    pub(crate) async fn admit_input(
        &self,
        input: impl Into<TerminalRequestInput>,
    ) -> EvidenceAdmissionResult {
        let submission = EvidenceSubmission::new(self.next_sequence(), input);
        self.admit_submission(submission).await
    }

    async fn admit(
        &self,
        sequence: SubmissionSequence,
        input: TerminalRequestInput,
        mut resources: SubmissionResources,
    ) -> EvidenceAdmissionResult {
        let request_id = input.request_id().clone();
        let reservation = match input
            .buffered_size_bytes()
            .and_then(|bytes| self.shared.reserve_bytes(bytes))
        {
            Ok(reservation) => reservation,
            Err(reason) => {
                resources.complete_receipt(RequestCompletionPersistence::Failed {
                    reason,
                    error_category: None,
                });
                return self.admission_gap(sequence, &request_id, reason);
            }
        };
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

    #[cfg(test)]
    fn admit_detached(
        &self,
        sequence: SubmissionSequence,
        input: impl Into<TerminalRequestInput>,
    ) -> EvidenceAdmissionResult {
        let input = input.into();
        let request_id = input.request_id().clone();
        let reservation = match input
            .buffered_size_bytes()
            .and_then(|bytes| self.shared.reserve_bytes(bytes))
        {
            Ok(reservation) => reservation,
            Err(reason) => return self.admission_gap(sequence, &request_id, reason),
        };
        let pending = PendingAdmission::new(
            sequence,
            input,
            SubmissionResources::default(),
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
        if let Some(guard) = self.post_commit_terminal_guard.as_ref() {
            guard.request_stop();
        }
        let started_at = Instant::now();
        let mut timed_out = tokio::time::timeout_at(deadline, self.wait_for_finalizations())
            .await
            .is_err();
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
                            + self.snapshot().notification_pending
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
            let result = match tokio::time::timeout_at(deadline, &mut notification_worker).await {
                Ok(result) => Some(result),
                Err(_) => {
                    crate::warn_event!(
                        "request_evidence.persisted_sink_drain_overdue",
                        pending = self.snapshot().notification_pending,
                        unfinished = self.snapshot().notification_pending,
                    );
                    notification_worker.abort();
                    aborted = aborted.saturating_add(1);
                    unfinished_handles = unfinished_handles.saturating_add(1);
                    timed_out = true;
                    None
                }
            };
            if let Some(terminal_guard) = self.post_commit_terminal_guard.as_ref() {
                if result.as_ref().is_some_and(Result::is_ok)
                    || (result.is_some() && terminal_guard.stop_requested())
                {
                    terminal_guard.report_stopped();
                } else if result.is_some() {
                    terminal_guard.report_terminal(TaskFailureCategory::JoinFailed);
                }
            }
            let retain_notification_worker = result.is_none();
            if let Some(Err(error)) = result {
                crate::error_event!(
                    "request_evidence.persisted_sink_worker_join_failed",
                    panicked = error.is_panic(),
                    cancelled = error.is_cancelled(),
                );
            }
            if retain_notification_worker {
                self.notification_worker
                    .lock()
                    .expect("post-commit notification worker lock poisoned")
                    .replace(notification_worker);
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
            .saturating_add(snapshot.notification_pending)
            .saturating_add(snapshot.finalizations_active)
            .saturating_add(unfinished_handles);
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
            notification_completed = report.notification_completed,
            notification_deferred = report.notification_deferred,
            notification_failed = report.notification_failed,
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
            notification_completed: totals.notification_completed,
            notification_deferred: totals.notification_deferred,
            notification_failed: totals.notification_failed,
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
