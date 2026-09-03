use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SubmissionPhase {
    Queued,
    InFlight,
}

pub(super) struct BufferedSubmission {
    pub(super) sequence: SubmissionSequence,
    pub(super) request_id: RequestRecordId,
    pub(super) envelope: Option<VersionedEvidenceEnvelope>,
    pub(super) resources: SubmissionResources,
    pub(super) _reservation: ByteReservation,
    pub(super) shared: Arc<WriterShared>,
    pub(super) phase: SubmissionPhase,
    pub(super) completed: bool,
}

impl BufferedSubmission {
    pub(super) fn new(
        sequence: SubmissionSequence,
        envelope: VersionedEvidenceEnvelope,
        resources: SubmissionResources,
        reservation: ByteReservation,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            request_id: envelope.request_id().clone(),
            envelope: Some(envelope),
            resources,
            _reservation: reservation,
            shared,
            phase: SubmissionPhase::Queued,
            completed: false,
        }
    }

    pub(super) fn mark_in_flight(&mut self) {
        self.phase = SubmissionPhase::InFlight;
        self.shared.mark_in_flight();
    }

    pub(super) fn take_envelope(&mut self) -> VersionedEvidenceEnvelope {
        self.envelope
            .take()
            .expect("buffered evidence Envelope should be consumed once")
    }

    pub(super) fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.resources.credit_lease.take()
    }

    pub(super) fn complete(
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

    pub(super) fn complete_inserted(
        mut self,
        attempt_count: u32,
    ) -> (SubmissionSequence, Arc<WriterShared>) {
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

pub(super) async fn supervise_dispatcher<F>(
    dispatcher: F,
    shared: Arc<WriterShared>,
    task_reporter: Option<TaskReporter>,
) where
    F: Future<Output = ()> + Send,
{
    if let Some(reporter) = task_reporter.as_ref() {
        reporter.entered_run_body();
    }
    let panicked = AssertUnwindSafe(dispatcher).catch_unwind().await.is_err();
    let stop_requested = task_reporter
        .as_ref()
        .is_some_and(TaskReporter::stop_requested);
    if panicked {
        shared.transition_to_failed();
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic);
        }
        crate::error_event!("persistence.request_record_dispatcher_panicked");
    } else if task_reporter.is_some() && !stop_requested {
        shared.transition_to_failed();
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::UnexpectedReturn);
        }
        crate::error_event!("persistence.request_record_dispatcher_returned");
    }
}

pub(super) async fn run_dispatcher(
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
