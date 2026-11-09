use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
};

use futures::FutureExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::service::{artifact::ArtifactCaptureHandle, metrics::process::ProcessMetrics};

use super::{
    DiagnosticEvent, EvidenceAdmissionResult, EvidenceErrorCategory, EvidenceGapReason,
    EvidenceSubmission, EvidenceWriter, RequestCompletionNotifier, RequestCompletionPersistence,
    RequestEvidenceFinish, RequestRecordId,
};

pub(crate) struct FrozenRequestEvidence {
    pub(crate) reservation: Option<super::writer::EvidenceReservation>,
    pub(crate) request_id: RequestRecordId,
    pub(crate) request_record: super::RequestRecordInput,
    pub(crate) capture: super::terminal::TerminalCapture,
    pub(crate) user_identity: cyder_domain::user::UserIdentity,
    pub(crate) diagnostic_events: Vec<DiagnosticEvent>,
    pub(crate) artifact_captures: Vec<ArtifactCaptureHandle>,
    pub(crate) dispatch_pricing:
        Option<crate::service::billing_context::accounting::FrozenDispatchPricing>,
    pub(crate) completion: Option<RequestCompletionNotifier>,
    pub(crate) sensitive_content_summary:
        Option<cyder_domain::sensitive_content::SensitiveContentSummary>,
}

impl FrozenRequestEvidence {
    async fn finalize(
        self,
        writer: &EvidenceWriter,
        process_metrics: &ProcessMetrics,
        shutdown: &CancellationToken,
    ) -> RequestEvidenceFinish {
        #[cfg(test)]
        let started = std::time::Instant::now();
        let FrozenRequestEvidence {
            mut reservation,
            request_id,
            request_record,
            user_identity,
            capture,
            diagnostic_events,
            artifact_captures,
            dispatch_pricing,
            sensitive_content_summary,
            mut completion,
        } = self;
        use crate::service::performance_log::{Stage, StageTiming};
        let mut timings = reservation
            .as_mut()
            .map(|reservation| reservation.take_stages())
            .unwrap_or_default();
        let mut artifact_initial_manifests = Vec::with_capacity(artifact_captures.len());
        let mut artifact_ownership = Vec::with_capacity(artifact_captures.len());
        let artifact_started = std::time::Instant::now();
        for capture in artifact_captures {
            let resolved = capture.resolve_for_finalization(shutdown).await;
            let (manifest, ownership) = resolved.into_parts();
            artifact_initial_manifests.push(manifest);
            artifact_ownership.extend(ownership);
        }
        timings.push(StageTiming::elapsed(Stage::ArtifactWait, artifact_started));
        #[cfg(test)]
        let capture_elapsed = started.elapsed();

        let sequence = writer.allocate_submission_sequence();
        let record_id = writer.allocate_record_id();
        // Only one prepared native input can wait outside the admitted byte
        // budget; the other reserved requests retain their bounded live facts.
        let preparation_started = std::time::Instant::now();
        let _preparation = writer.prepare_input().await;
        timings.push(StageTiming::elapsed(
            Stage::TerminalPreparationWait,
            preparation_started,
        ));
        let build_started = std::time::Instant::now();
        let prepared = (|| -> Result<super::writer::TerminalRequestInput, super::terminal::TerminalBuildError> {
            let input = super::terminal::build_terminal_input(
                record_id,
                chrono::Utc::now().timestamp_millis(),
                user_identity,
                request_record,
                capture,
                dispatch_pricing,
                artifact_initial_manifests,
                sensitive_content_summary,
            )?;
            if let Some(completion) = completion.as_mut() {
                completion.set_terminal(&input.terminal());
            }
            process_metrics.record_terminal(&input.terminal(), &diagnostic_events);
            #[cfg(test)]
            writer.capture_native_input_for_test(&input);
            Ok(input)
        })();
        timings.push(StageTiming::elapsed(Stage::TerminalBuild, build_started));
        let input = match prepared {
            Ok(input) => input,
            Err(error) => {
                let category = error.category();
                let reason = error.to_string();
                #[cfg(test)]
                eprintln!("test terminal input rejected: {reason}");
                crate::error_event!(
                    "persistence.request_record_freeze_failed",
                    field = "terminal_input",
                    reason = reason
                );
                writer.complete_freeze_gap(
                    sequence,
                    &request_id,
                    EvidenceGapReason::FreezeInvalid,
                    category,
                );
                if let Some(completion) = completion.take() {
                    completion.complete(RequestCompletionPersistence::Failed {
                        reason: EvidenceGapReason::FreezeInvalid,
                        error_category: Some(category),
                    });
                }
                return RequestEvidenceFinish::InvalidSnapshot;
            }
        };
        let submission =
            EvidenceSubmission::with_resources(sequence, input, artifact_ownership, completion)
                .with_reservation(reservation)
                .with_stages(timings);

        let finish = match writer.admit_submission(submission).await {
            EvidenceAdmissionResult::Accepted(_) => RequestEvidenceFinish::Submitted,
            EvidenceAdmissionResult::Gap { .. } => RequestEvidenceFinish::WriterRejected,
        };
        #[cfg(test)]
        if started.elapsed() > std::time::Duration::from_millis(500) {
            static LOGGED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12 {
                eprintln!(
                    "statistics_finalizer_slow request={} capture_ms={} total_ms={}",
                    request_id.as_str(),
                    capture_elapsed.as_millis(),
                    started.elapsed().as_millis()
                );
            }
        }
        finish
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EvidenceFinalizationSnapshot {
    pub(crate) accepting: bool,
    pub(crate) capacity: usize,
    pub(crate) active: usize,
    pub(crate) active_high_water: usize,
    pub(crate) submitted: u64,
    pub(crate) completed: u64,
    pub(crate) writer_rejected: u64,
    pub(crate) rejected: u64,
    pub(crate) panicked: u64,
}

struct EvidenceFinalizationState {
    accepting: bool,
    active: usize,
    active_high_water: usize,
    submitted: u64,
    completed: u64,
    writer_rejected: u64,
    rejected: u64,
    panicked: u64,
}

pub(crate) struct EvidenceFinalizer {
    writer: Arc<EvidenceWriter>,
    process_metrics: Arc<ProcessMetrics>,
    #[cfg(test)]
    capacity: usize,
    slots: Arc<Semaphore>,
    shutdown: CancellationToken,
    state: Mutex<EvidenceFinalizationState>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    changed: tokio::sync::Notify,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EvidenceFinalizerDrainReport {
    pub(crate) completed: bool,
    pub(crate) timed_out: bool,
    pub(crate) completed_count: usize,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
    pub(crate) gaps: u64,
}

impl EvidenceFinalizer {
    pub(crate) async fn reserve_request(
        &self,
    ) -> Result<super::writer::EvidenceReservation, EvidenceGapReason> {
        if !self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned")
            .accepting
        {
            return Err(EvidenceGapReason::WriterNotAccepting);
        }
        let permit = Arc::clone(&self.slots)
            .try_acquire_owned()
            .map_err(|_| EvidenceGapReason::AdmissionTaskUnavailable)?;
        self.writer.reserve_request(permit).await
    }
    #[cfg(test)]
    pub(crate) fn new(writer: Arc<EvidenceWriter>, capacity: usize) -> Self {
        Self::new_with_process_metrics(writer, capacity, Arc::new(ProcessMetrics::new(false)))
    }

    pub(crate) fn new_with_process_metrics(
        writer: Arc<EvidenceWriter>,
        capacity: usize,
        process_metrics: Arc<ProcessMetrics>,
    ) -> Self {
        let capacity = capacity.max(1);
        Self {
            writer,
            process_metrics,
            #[cfg(test)]
            capacity,
            slots: Arc::new(Semaphore::new(capacity)),
            shutdown: CancellationToken::new(),
            state: Mutex::new(EvidenceFinalizationState {
                accepting: true,
                active: 0,
                active_high_water: 0,
                submitted: 0,
                completed: 0,
                writer_rejected: 0,
                rejected: 0,
                panicked: 0,
            }),
            tasks: Mutex::new(Vec::new()),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub(crate) fn submit(self: &Arc<Self>, frozen: FrozenRequestEvidence) -> RequestEvidenceFinish {
        let request_id = frozen.request_id.clone();
        let runtime = match tokio::runtime::Handle::try_current() {
            Ok(runtime) => runtime,
            Err(_) => return self.reject(frozen, request_id),
        };
        let permit = match if frozen.reservation.is_some() {
            Ok(None)
        } else {
            Arc::clone(&self.slots).try_acquire_owned().map(Some)
        } {
            Ok(permit) => permit,
            Err(_) => return self.reject(frozen, request_id),
        };
        let mut tasks = self
            .tasks
            .lock()
            .expect("Evidence finalization task registry lock poisoned");
        tasks.retain(|task| !task.is_finished());
        {
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            if !state.accepting {
                drop(state);
                return self.reject(frozen, request_id);
            }
            state.active = state.active.saturating_add(1);
            state.active_high_water = state.active_high_water.max(state.active);
            state.submitted = state.submitted.saturating_add(1);
        }
        self.writer.mark_finalization_started();
        let registry = Arc::clone(self);
        let task = runtime.spawn(async move {
            let guard = FinalizationGuard::new(Arc::clone(&registry), permit);
            let result = AssertUnwindSafe(frozen.finalize(
                &registry.writer,
                &registry.process_metrics,
                &registry.shutdown,
            ))
            .catch_unwind()
            .await;
            match result {
                Ok(finish) => registry.record_finish(finish),
                Err(_) => {
                    registry.record_panic(&request_id);
                    crate::error_event!("persistence.request_evidence_finalization_panicked");
                }
            }
            drop(guard);
        });
        tasks.push(task);
        RequestEvidenceFinish::Submitted
    }

    fn reject(
        &self,
        mut frozen: FrozenRequestEvidence,
        request_id: RequestRecordId,
    ) -> RequestEvidenceFinish {
        if let Some(completion) = frozen.completion.take() {
            completion.complete(RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::AdmissionTaskUnavailable,
                error_category: Some(EvidenceErrorCategory::RuntimeQueueFull),
            });
        }
        let sequence = self.writer.allocate_submission_sequence();
        self.writer.complete_freeze_gap(
            sequence,
            &request_id,
            EvidenceGapReason::AdmissionTaskUnavailable,
            EvidenceErrorCategory::RuntimeQueueFull,
        );
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.rejected = state.rejected.saturating_add(1);
        RequestEvidenceFinish::WriterRejected
    }

    fn record_finish(&self, finish: RequestEvidenceFinish) {
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.completed = state.completed.saturating_add(1);
        if finish == RequestEvidenceFinish::WriterRejected {
            state.writer_rejected = state.writer_rejected.saturating_add(1);
        }
    }

    fn record_panic(&self, request_id: &RequestRecordId) {
        let sequence = self.writer.allocate_submission_sequence();
        self.writer.complete_freeze_gap(
            sequence,
            request_id,
            EvidenceGapReason::AdmissionTaskUnavailable,
            EvidenceErrorCategory::Invariant,
        );
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.panicked = state.panicked.saturating_add(1);
    }

    fn complete_active(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.active = state.active.saturating_sub(1);
        drop(state);
        self.writer.mark_finalization_completed();
        self.changed.notify_waiters();
    }

    pub(crate) async fn flush(&self) {
        self.wait_until_idle().await;
    }

    pub(crate) async fn close_and_drain_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> EvidenceFinalizerDrainReport {
        let tasks = {
            let mut tasks = self
                .tasks
                .lock()
                .expect("Evidence finalization task registry lock poisoned");
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            state.accepting = false;
            std::mem::take(&mut *tasks)
        };
        self.shutdown.cancel();
        let task_count = tasks.len();
        let mut report = EvidenceFinalizerDrainReport::default();
        let mut retained = Vec::new();
        let mut tasks = tasks.into_iter();
        while let Some(mut task) = tasks.next() {
            match tokio::time::timeout_at(deadline, &mut task).await {
                Ok(_) => report.completed_count = report.completed_count.saturating_add(1),
                Err(_) => {
                    task.abort();
                    report.aborted = report.aborted.saturating_add(1);
                    retained.push(task);
                    for task in tasks {
                        task.abort();
                        report.aborted = report.aborted.saturating_add(1);
                        retained.push(task);
                    }
                    report.timed_out = true;
                    break;
                }
            }
        }
        self.tasks
            .lock()
            .expect("Evidence finalization task registry lock poisoned")
            .extend(retained);
        let state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        report.unfinished = state.active.max(report.aborted);
        report.gaps = state
            .writer_rejected
            .saturating_add(state.rejected)
            .saturating_add(state.panicked);
        report.completed =
            !report.timed_out && report.completed_count == task_count && report.unfinished == 0;
        report
    }

    #[cfg(test)]
    fn spawn_pending_finalization_for_test(self: &Arc<Self>, started: Arc<tokio::sync::Notify>) {
        let permit = Arc::clone(&self.slots)
            .try_acquire_owned()
            .expect("test finalization slot should be available");
        let mut tasks = self
            .tasks
            .lock()
            .expect("Evidence finalization task registry lock poisoned");
        {
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            assert!(state.accepting, "test task requires open admission");
            state.active = state.active.saturating_add(1);
            state.submitted = state.submitted.saturating_add(1);
        }
        self.writer.mark_finalization_started();
        let registry = Arc::clone(self);
        tasks.push(tokio::spawn(async move {
            let _guard = FinalizationGuard::new(registry, Some(permit));
            started.notify_one();
            std::future::pending::<()>().await;
        }));
    }

    async fn wait_until_idle(&self) {
        loop {
            let changed = self.changed.notified();
            if self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned")
                .active
                == 0
            {
                return;
            }
            changed.await;
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> EvidenceFinalizationSnapshot {
        let state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        EvidenceFinalizationSnapshot {
            accepting: state.accepting,
            capacity: self.capacity,
            active: state.active,
            active_high_water: state.active_high_water,
            submitted: state.submitted,
            completed: state.completed,
            writer_rejected: state.writer_rejected,
            rejected: state.rejected,
            panicked: state.panicked,
        }
    }
}

struct FinalizationGuard {
    registry: Arc<EvidenceFinalizer>,
    _permit: Option<OwnedSemaphorePermit>,
}

impl FinalizationGuard {
    fn new(registry: Arc<EvidenceFinalizer>, permit: Option<OwnedSemaphorePermit>) -> Self {
        Self {
            registry,
            _permit: permit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::TestDatabase;

    #[tokio::test]
    async fn expired_deadline_aborts_owned_finalization_and_repeat_reaps_it() {
        let database =
            TestDatabase::new_sqlite_default("evidence-finalizer-expired-drain.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 1));
        let started = Arc::new(tokio::sync::Notify::new());
        finalizer.spawn_pending_finalization_for_test(Arc::clone(&started));
        started.notified().await;

        let first = finalizer
            .close_and_drain_until(tokio::time::Instant::now())
            .await;
        assert!(!first.completed);
        assert_eq!(first.completed_count, 0);
        assert!(first.timed_out);
        assert_eq!(first.aborted, 1);
        assert_eq!(first.unfinished, 1);

        while finalizer.snapshot().active != 0 {
            tokio::task::yield_now().await;
        }
        let repeated = finalizer
            .close_and_drain_until(tokio::time::Instant::now() + std::time::Duration::from_secs(1))
            .await;
        assert!(repeated.completed);
        assert_eq!(repeated.completed_count, 1);
        assert_eq!(repeated.unfinished, 0);
        writer.close_and_drain().await;
    }
}

impl Drop for FinalizationGuard {
    fn drop(&mut self) {
        self.registry.complete_active();
    }
}
