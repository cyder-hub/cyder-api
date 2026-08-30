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
    service::{artifact::ArtifactOwnershipGuard, runtime::credit::CreditRuntimeLease},
};
use cyder_database::{
    credit_account::CreditAccountSnapshot,
    request_record::{
        EvidenceConflictKind, EvidencePersistenceError, PersistOutcome, RequestRecordRepository,
    },
    runtime::{DatabaseBackendKind, DatabaseRuntime},
};

use super::{
    EvidenceDrainReport, EvidenceErrorCategory, EvidenceFlushReport, EvidenceGapReason,
    EvidenceGapSample, EvidenceSubmissionOutcome, EvidenceWriterLifecycle, EvidenceWriterSnapshot,
    RECENT_EVIDENCE_GAP_LIMIT, RequestRecordId, SubmissionSequence, VersionedEvidenceEnvelope,
};

#[cfg(test)]
use super::{EvidenceEnvelopeV11, EvidenceEnvelopeValidationError, RequestRecord};

mod admission;
mod barrier;
mod dispatcher;
mod persistence;
mod sink;
mod state;
#[cfg(test)]
mod tests;

use admission::{AdmissionWaiterGuard, ByteReservation, PendingAdmission, SubmissionResources};
use barrier::{BarrierTotals, FlushBarrierState};
use dispatcher::{BufferedSubmission, SubmissionPhase, run_dispatcher, supervise_dispatcher};
#[cfg(test)]
use persistence::retry_delay;
use persistence::{
    EvidencePersister, RepositoryEvidencePersister, RetrySleeper, TokioRetrySleeper,
    process_submission,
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
    RequestRecordPersistedSinkFanout,
};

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
        self.admit(
            submission.sequence,
            submission.envelope,
            submission.resources,
        )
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
        self.admit_detached(sequence, envelope.into()).accepted()
    }

    #[cfg(test)]
    pub(crate) async fn admit_envelope<E>(&self, envelope: E) -> EvidenceAdmissionResult
    where
        E: Into<VersionedEvidenceEnvelope>,
    {
        let submission = EvidenceSubmission::new(self.next_sequence(), envelope);
        self.admit_submission(submission).await
    }

    async fn admit(
        &self,
        sequence: SubmissionSequence,
        envelope: VersionedEvidenceEnvelope,
        resources: SubmissionResources,
    ) -> EvidenceAdmissionResult {
        let request_id = envelope.request_id().clone();
        let reservation = match self.shared.reserve_bytes(envelope.canonical_size_bytes()) {
            Ok(reservation) => reservation,
            Err(reason) => return self.admission_gap(sequence, &request_id, reason),
        };
        let pending = PendingAdmission::new(
            sequence,
            envelope,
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
        envelope: VersionedEvidenceEnvelope,
    ) -> EvidenceAdmissionResult {
        let request_id = envelope.request_id().clone();
        let reservation = match self.shared.reserve_bytes(envelope.canonical_size_bytes()) {
            Ok(reservation) => reservation,
            Err(reason) => return self.admission_gap(sequence, &request_id, reason),
        };
        let pending = PendingAdmission::new(
            sequence,
            envelope,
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
