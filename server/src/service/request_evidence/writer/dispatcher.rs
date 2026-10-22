use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SubmissionPhase {
    Queued,
    InFlight,
}

pub(super) struct BufferedSubmission {
    pub(super) sequence: SubmissionSequence,
    pub(super) request_id: RequestRecordId,
    pub(super) input: Option<TerminalRequestInput>,
    pub(super) resources: SubmissionResources,
    pub(super) _reservation: ByteReservation,
    pub(super) shared: Arc<WriterShared>,
    pub(super) phase: SubmissionPhase,
    pub(super) completed: bool,
}

impl BufferedSubmission {
    pub(super) fn new(
        sequence: SubmissionSequence,
        input: TerminalRequestInput,
        resources: SubmissionResources,
        reservation: ByteReservation,
        shared: Arc<WriterShared>,
    ) -> Self {
        Self {
            sequence,
            request_id: input.request_id().clone(),
            input: Some(input),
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

    pub(super) fn take_input(&mut self) -> TerminalRequestInput {
        self.input
            .take()
            .expect("buffered terminal Evidence input should be consumed once")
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
        let persistence = match outcome {
            EvidenceSubmissionOutcome::Inserted => RequestCompletionPersistence::Inserted,
            EvidenceSubmissionOutcome::AlreadyPersisted => {
                RequestCompletionPersistence::AlreadyPersisted
            }
            EvidenceSubmissionOutcome::Conflict(reason)
            | EvidenceSubmissionOutcome::Gap(reason) => RequestCompletionPersistence::Failed {
                reason,
                error_category,
            },
        };
        self.resources.complete_receipt(persistence);
        self.shared.complete(
            self.phase,
            self.sequence,
            &self.request_id,
            outcome,
            attempt_count,
            error_category,
            false,
        );
        self.completed = true;
    }

    pub(super) fn complete_committed(
        mut self,
        attempt_count: u32,
        already_persisted: bool,
    ) -> (
        SubmissionSequence,
        Arc<WriterShared>,
        Option<RequestCompletionNotifier>,
    ) {
        let sequence = self.sequence;
        let shared = Arc::clone(&self.shared);
        let completion = self.resources.take_completion();
        self.shared.complete(
            self.phase,
            self.sequence,
            &self.request_id,
            if already_persisted {
                EvidenceSubmissionOutcome::AlreadyPersisted
            } else {
                EvidenceSubmissionOutcome::Inserted
            },
            attempt_count,
            None,
            true,
        );
        self.completed = true;
        (sequence, shared, completion)
    }
}

impl Drop for BufferedSubmission {
    fn drop(&mut self) {
        if !self.completed {
            self.resources
                .complete_receipt(RequestCompletionPersistence::Failed {
                    reason: EvidenceGapReason::WorkerPanicked,
                    error_category: Some(EvidenceErrorCategory::Invariant),
                });
            self.shared.complete(
                self.phase,
                self.sequence,
                &self.request_id,
                EvidenceSubmissionOutcome::Gap(EvidenceGapReason::WorkerPanicked),
                0,
                Some(EvidenceErrorCategory::Invariant),
                false,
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
