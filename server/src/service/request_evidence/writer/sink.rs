use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotificationOutcome {
    Completed,
    Deferred,
    Failed,
}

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
            #[cfg(test)]
            let started = std::time::Instant::now();
            match AssertUnwindSafe(sink.on_request_record_persisted(context.clone()))
                .catch_unwind()
                .await
            {
                Ok(Ok(())) => {}
                Ok(Err(RequestRecordPersistedSinkError::IngestFailed)) => {
                    #[cfg(test)]
                    {
                        static LOGGED: std::sync::atomic::AtomicUsize =
                            std::sync::atomic::AtomicUsize::new(0);
                        if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 24 {
                            eprintln!("statistics_fanout_failure sink_index={sink_index}");
                        }
                    }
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
            #[cfg(test)]
            if started.elapsed() > std::time::Duration::from_millis(500) {
                static LOGGED: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 16 {
                    eprintln!(
                        "statistics_fanout_slow sink_index={} elapsed_ms={}",
                        sink_index,
                        started.elapsed().as_millis()
                    );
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
    pub(crate) user_account: Option<UserAccountSnapshot>,
    #[cfg(test)]
    pub(crate) final_error_stage: Option<cyder_domain::enums::ExecutionStage>,
    #[cfg(test)]
    pub(crate) response_visibility: cyder_domain::enums::ResponseVisibility,
}

pub(super) struct PostCommitNotification {
    pub(super) sequence: SubmissionSequence,
    pub(super) context: Option<RequestRecordPersistedContext>,
    pub(super) credit_lease: Option<CreditRuntimeLease>,
    pub(super) shared: Arc<WriterShared>,
    pub(super) completed: bool,
}

impl PostCommitNotification {
    pub(super) fn new(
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

    pub(super) fn take_context(&mut self) -> RequestRecordPersistedContext {
        self.context
            .take()
            .expect("post-commit notification context should be consumed once")
    }

    pub(super) fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.credit_lease.take()
    }

    pub(super) fn complete(mut self, outcome: NotificationOutcome) {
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

pub(super) async fn dispatch_post_commit_notification(
    sender: &mpsc::Sender<PostCommitNotification>,
    submission: BufferedSubmission,
    attempt_count: u32,
    context: RequestRecordPersistedContext,
    credit_lease: Option<CreditRuntimeLease>,
) {
    match sender.clone().try_reserve_owned() {
        Ok(permit) => {
            let (sequence, shared, completion) = submission.complete_inserted(attempt_count);
            if let Some(completion) = completion {
                completion.complete(RequestCompletionPersistence::Inserted);
            }
            shared.mark_notification_pending();
            permit.send(PostCommitNotification::new(
                sequence,
                context,
                credit_lease,
                shared,
            ));
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            let (sequence, shared, completion) = submission.complete_inserted(attempt_count);
            shared.complete_notification(sequence, NotificationOutcome::Deferred, false);
            if let Some(completion) = completion {
                completion.complete(RequestCompletionPersistence::Inserted);
            }
            crate::warn_event!(
                "request_evidence.persisted_sink_deferred",
                reason = "queue_full",
            );
            if let Some(lease) = credit_lease {
                lease.release().await;
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            let (sequence, shared, completion) = submission.complete_inserted(attempt_count);
            shared.complete_notification(sequence, NotificationOutcome::Deferred, false);
            if let Some(completion) = completion {
                completion.complete(RequestCompletionPersistence::Inserted);
            }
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

pub(super) async fn run_notification_worker(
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

pub(super) async fn supervise_notification_worker<F>(worker: F, task_reporter: Option<TaskReporter>)
where
    F: Future<Output = ()> + Send,
{
    if let Some(reporter) = task_reporter.as_ref() {
        reporter.entered_run_body();
    }
    let panicked = AssertUnwindSafe(worker).catch_unwind().await.is_err();
    let stop_requested = task_reporter
        .as_ref()
        .is_some_and(TaskReporter::stop_requested);
    if panicked {
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::Panic);
        }
        crate::error_event!("request_evidence.persisted_sink_worker_panicked");
    } else if task_reporter.is_some() && !stop_requested {
        if let Some(reporter) = task_reporter.as_ref() {
            reporter
                .terminal_guard()
                .report_terminal(TaskFailureCategory::UnexpectedReturn);
        }
        crate::error_event!("request_evidence.persisted_sink_worker_returned");
    }
}
