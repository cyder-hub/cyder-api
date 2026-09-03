use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

use super::*;
use tokio::sync::{Mutex as TokioMutex, Notify};
use {
    crate::config::DatabaseIoConfig,
    crate::service::lifecycle::{
        CriticalTaskFault, TASK_CATALOG, TaskFailureCategory, TaskId, TaskState, TaskSupervisor,
    },
    cyder_database::{
        TestDatabase, error::PersistenceError, runtime::DatabaseWorkload,
        test_support::TestPostgresAdvisoryLock,
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ModelKind, RequestOperation, RequestStreamMode,
        ResponseVisibility, UpstreamProfileType, UpstreamProtocol,
    },
    cyder_domain::request_evidence::*,
};

fn evidence_supervision(
    persistence_enabled: bool,
    post_commit_enabled: bool,
) -> (Arc<TaskSupervisor>, EvidenceTaskReporters) {
    let supervisor = TaskSupervisor::new();
    let mut persistence = None;
    let mut post_commit = None;
    for entry in TASK_CATALOG {
        let enabled = match entry.task_id {
            TaskId::RequestEvidencePersistence => persistence_enabled,
            TaskId::RequestEvidencePostCommit => post_commit_enabled,
            _ => false,
        };
        let reporter = supervisor
            .register(entry.task_id, entry.policy, enabled)
            .expect("fixed Evidence task should register");
        match entry.task_id {
            TaskId::RequestEvidencePersistence => persistence = Some(reporter),
            TaskId::RequestEvidencePostCommit => post_commit = Some(reporter),
            _ => {}
        }
    }
    supervisor.seal().expect("fixed test catalog should seal");
    (
        supervisor,
        EvidenceTaskReporters {
            persistence: persistence.expect("persistence reporter must be registered"),
            post_commit: post_commit.expect("post-commit reporter must be registered"),
        },
    )
}

fn writer_shared_with_reporters(reporters: &EvidenceTaskReporters) -> Arc<WriterShared> {
    Arc::new(WriterShared {
        config: EvidenceWriterConfig::default(),
        state: Mutex::new(WriterRuntimeState::default()),
        log_throttle: Mutex::new(EvidenceLogThrottle::default()),
        changed: Notify::new(),
        persistence_task_reporter: Some(reporters.persistence.clone()),
        post_commit_task_reporter: Some(reporters.post_commit.clone()),
    })
}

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
        logical_model: None,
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
        upstream_outcome: cyder_domain::enums::UpstreamOutcome::Succeeded,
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
        envelope: &VersionedEvidenceEnvelope,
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
        _envelope: &VersionedEvidenceEnvelope,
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
        persistence_task_reporter: None,
        post_commit_task_reporter: None,
    });

    supervise_dispatcher(
        async {
            panic!("scripted dispatcher panic sentinel");
        },
        Arc::clone(&shared),
        None,
    )
    .await;

    assert_eq!(shared.lifecycle(), EvidenceWriterLifecycle::Failed);
    assert!(matches!(
        shared.reserve_bytes(1),
        Err(EvidenceGapReason::WriterNotAccepting)
    ));
}

#[tokio::test]
async fn persistence_panic_closes_authoritative_lifecycle_before_critical_fault_is_visible() {
    let (supervisor, reporters) = evidence_supervision(true, false);
    let shared = writer_shared_with_reporters(&reporters);
    let (release_sender, release_receiver) = tokio::sync::oneshot::channel();
    let mut fault_receiver = supervisor.subscribe_critical_fault();
    let worker = tokio::spawn(supervise_dispatcher(
        async move {
            let _ = release_receiver.await;
            panic!("supervised persistence panic canary");
        },
        Arc::clone(&shared),
        Some(reporters.persistence.clone()),
    ));
    supervisor
        .wait_for_startup()
        .await
        .expect("dispatcher run body should satisfy startup");

    release_sender
        .send(())
        .expect("controlled dispatcher should still be waiting");
    fault_receiver
        .changed()
        .await
        .expect("critical fault sender must remain alive");

    assert_eq!(shared.lifecycle(), EvidenceWriterLifecycle::Failed);
    assert!(!shared.snapshot().lifecycle.accepting());
    assert_eq!(
        *fault_receiver.borrow(),
        Some(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        })
    );
    worker
        .await
        .expect("supervisor wrapper should catch the panic");
    let task = supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()];
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
    assert_eq!(task.failure_counts.get(TaskFailureCategory::JoinFailed), 0);
}

#[tokio::test]
async fn persistence_panic_during_stop_remains_failed_and_critical() {
    let (supervisor, reporters) = evidence_supervision(true, false);
    let shared = writer_shared_with_reporters(&reporters);
    assert!(reporters.persistence.entered_run_body());
    assert!(supervisor.request_stop());

    supervise_dispatcher(
        async {
            panic!("supervised persistence shutdown panic canary");
        },
        Arc::clone(&shared),
        Some(reporters.persistence.clone()),
    )
    .await;

    assert_eq!(shared.lifecycle(), EvidenceWriterLifecycle::Failed);
    let task = supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()];
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
    assert_eq!(
        *supervisor.subscribe_critical_fault().borrow(),
        Some(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        })
    );
}

#[tokio::test]
async fn post_commit_panic_during_stop_remains_degraded() {
    let (supervisor, reporters) = evidence_supervision(false, true);
    assert!(reporters.post_commit.entered_run_body());
    assert!(supervisor.request_stop());

    sink::supervise_notification_worker(
        async {
            panic!("supervised post-commit shutdown panic canary");
        },
        Some(reporters.post_commit.clone()),
    )
    .await;

    let task = supervisor.snapshot().tasks[TaskId::RequestEvidencePostCommit.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
}

#[tokio::test]
async fn persistence_unexpected_return_is_critical_and_keeps_writer_as_the_lifecycle_authority() {
    let (supervisor, reporters) = evidence_supervision(true, false);
    let shared = writer_shared_with_reporters(&reporters);

    supervise_dispatcher(
        async {},
        Arc::clone(&shared),
        Some(reporters.persistence.clone()),
    )
    .await;

    assert_eq!(shared.lifecycle(), EvidenceWriterLifecycle::Failed);
    assert_eq!(
        *supervisor.subscribe_critical_fault().borrow(),
        Some(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::UnexpectedReturn,
        })
    );
    let task = supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()];
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(
        task.failure_counts
            .get(TaskFailureCategory::UnexpectedReturn),
        1
    );
}

#[test]
fn persistence_and_post_commit_outcomes_drive_independent_degradation_and_recovery() {
    let (supervisor, reporters) = evidence_supervision(true, true);
    let shared = writer_shared_with_reporters(&reporters);
    assert!(reporters.persistence.entered_run_body());
    assert!(reporters.post_commit.entered_run_body());

    let first = shared.next_sequence();
    shared.complete(
        SubmissionPhase::Queued,
        first,
        &RequestRecordId::parse("10000000-0000-4000-8000-000000000001")
            .expect("request id should be valid"),
        EvidenceSubmissionOutcome::AlreadyPersisted,
        1,
        None,
    );
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()].state,
        TaskState::Running
    );

    let second = shared.next_sequence();
    shared.record_gap(
        second,
        &RequestRecordId::parse("10000000-0000-4000-8000-000000000002")
            .expect("request id should be valid"),
        EvidenceGapReason::PermanentPersistenceError,
        1,
        Some(EvidenceErrorCategory::Execution),
    );
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()].state,
        TaskState::Degraded
    );

    let third = shared.next_sequence();
    shared.complete(
        SubmissionPhase::Queued,
        third,
        &RequestRecordId::parse("10000000-0000-4000-8000-000000000003")
            .expect("request id should be valid"),
        EvidenceSubmissionOutcome::AlreadyPersisted,
        1,
        None,
    );
    let persistence = supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()];
    assert_eq!(persistence.state, TaskState::Running);
    assert_eq!(
        persistence
            .failure_counts
            .get(TaskFailureCategory::TickFailed),
        1
    );

    let fourth = shared.next_sequence();
    shared.complete_notification(fourth, NotificationOutcome::Completed, false);
    let fifth = shared.next_sequence();
    shared.complete_notification(fifth, NotificationOutcome::Deferred, false);
    let sixth = shared.next_sequence();
    shared.complete_notification(sixth, NotificationOutcome::Completed, false);
    let seventh = shared.next_sequence();
    shared.complete_notification(seventh, NotificationOutcome::Failed, false);
    let post_commit = supervisor.snapshot().tasks[TaskId::RequestEvidencePostCommit.index()];
    assert_eq!(post_commit.state, TaskState::Degraded);
    assert_eq!(
        post_commit
            .failure_counts
            .get(TaskFailureCategory::TickFailed),
        2
    );
    assert_eq!(shared.lifecycle(), EvidenceWriterLifecycle::Open);
    assert!(supervisor.subscribe_critical_fault().borrow().is_none());
}

#[tokio::test]
async fn persistence_join_failure_is_classified_after_authoritative_lifecycle_fails() {
    let database = TestDatabase::new_sqlite_default("evidence-supervision-join.sqlite").await;
    let (supervisor, reporters) = evidence_supervision(true, true);
    let sink: Arc<dyn RequestRecordPersistedSink> = Arc::new(CapturingSink::default());
    let writer = EvidenceWriter::with_config_sink_and_task_reporters(
        database.runtime(),
        EvidenceWriterConfig::default(),
        sink,
        reporters,
    );
    supervisor
        .wait_for_startup()
        .await
        .expect("both Evidence run bodies should enter");

    writer.abort_persistence_worker_for_test().await;
    writer.close_and_drain().await;

    assert_eq!(writer.snapshot().lifecycle, EvidenceWriterLifecycle::Failed);
    assert_eq!(
        *supervisor.subscribe_critical_fault().borrow(),
        Some(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::JoinFailed,
        })
    );
    let task = supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()];
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(task.failure_counts.get(TaskFailureCategory::JoinFailed), 1);
}

#[tokio::test]
async fn normal_evidence_drain_preserves_component_join_ownership_and_records_stopped() {
    let database = TestDatabase::new_sqlite_default("evidence-supervision-drain.sqlite").await;
    let (supervisor, reporters) = evidence_supervision(true, true);
    let sink: Arc<dyn RequestRecordPersistedSink> = Arc::new(CapturingSink::default());
    let writer = EvidenceWriter::with_config_sink_and_task_reporters(
        database.runtime(),
        EvidenceWriterConfig::default(),
        sink,
        reporters,
    );
    supervisor
        .wait_for_startup()
        .await
        .expect("both Evidence run bodies should enter");

    assert!(supervisor.request_stop());
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestEvidencePersistence.index()].state,
        TaskState::Stopping
    );
    writer.close_and_drain().await;

    let snapshot = supervisor.snapshot();
    for task_id in [
        TaskId::RequestEvidencePersistence,
        TaskId::RequestEvidencePostCommit,
    ] {
        let task = snapshot.tasks[task_id.index()];
        assert_eq!(task.state, TaskState::Stopped);
        for category in TaskFailureCategory::ALL {
            assert_eq!(task.failure_counts.get(category), 0);
        }
    }
    assert_eq!(writer.snapshot().lifecycle, EvidenceWriterLifecycle::Closed);
    assert!(supervisor.subscribe_critical_fault().borrow().is_none());
}

#[tokio::test]
async fn transient_failures_retry_the_same_frozen_v4_artifacts_with_jitter_and_recovery() {
    let database = TestDatabase::new_sqlite_default("evidence-writer-retry-recovery.sqlite").await;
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
    let failed_artifact = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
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
    let database = TestDatabase::new_sqlite_default("evidence-writer-retry-terminal.sqlite").await;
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
    let database = TestDatabase::new_sqlite_default("evidence-writer-retry-budget.sqlite").await;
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
    let database = TestDatabase::new_sqlite_default("evidence-writer-attempt-panic.sqlite").await;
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
    let database = TestDatabase::new_sqlite_default("evidence-writer-conflict-gap.sqlite").await;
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
    let database = TestDatabase::new_sqlite_default("evidence-writer-flush-targets.sqlite").await;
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
        cyder_database::metrics::count_ingested_request_record_markers(&database)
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
        cyder_database::metrics::count_ingested_request_record_markers(&database)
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
                response_visibility: cyder_domain::enums::ResponseVisibility::HeadersCommitted,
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

#[tokio::test(start_paused = true)]
async fn expired_drain_deadline_aborts_owned_worker_and_repeated_close_reuses_report() {
    let database = TestDatabase::new_sqlite_default("evidence-writer-expired-drain.sqlite").await;
    let persister = Arc::new(FirstCallBlockingPersister::new());
    let sleeper = Arc::new(CapturingSleeper::default());
    let persister_dependency: Arc<dyn EvidencePersister> = persister.clone();
    let sleeper_dependency: Arc<dyn RetrySleeper> = sleeper;
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        persister_dependency,
        sleeper_dependency,
    );
    assert!(writer.submit(record("1a000000-0000-4000-8000-000000000002")));
    persister.started.notified().await;

    let first = writer
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert!(!first.completed);
    assert_eq!(first.completed_count, 0);
    assert!(first.timed_out);
    assert!(first.aborted >= 1);
    assert!(first.unfinished >= 1);
    assert_eq!(writer.snapshot().last_drain_report, Some(first.clone()));

    let repeated = writer
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert_eq!(repeated, first);
    persister.release.notify_waiters();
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
                .run_test_operation(DatabaseWorkload::Foreground, move || {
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
        cyder_database::test_support::process_peak_resident_kib().unwrap_or(0),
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
                .run_test_operation(DatabaseWorkload::Foreground, move || {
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
                .run_test_operation(DatabaseWorkload::Foreground, move || {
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
    let writer = EvidenceWriter::with_config(Arc::clone(&runtime), writer_config(1, 1, 25, budget));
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
        cyder_database::metrics::count_ingested_request_record_markers(&database)
            .await
            .expect("RequestRecord marker count should query"),
        1
    );
    writer.close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 database"]
async fn postgres_writer_concurrency_retry_recovery_and_metrics_contract() {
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

    database
        .execute_unbounded_fixture_batch(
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
        )
        .await;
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
    database
        .execute_unbounded_fixture_batch(
            "DROP TRIGGER evidence_serialization_once_trigger ON request_record;
         DROP FUNCTION evidence_serialization_once();
         DROP SEQUENCE evidence_serialization_once_seq;",
        )
        .await;

    database
        .execute_unbounded_fixture_batch(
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
        )
        .await;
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
    database
        .execute_unbounded_fixture_batch(
            "DROP TRIGGER evidence_disconnect_once_trigger ON request_record;
         DROP FUNCTION evidence_disconnect_once();
         DROP SEQUENCE evidence_disconnect_once_seq;",
        )
        .await;

    database
        .execute_unbounded_fixture_batch(format!(
            "CREATE FUNCTION evidence_advisory_gate() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             PERFORM pg_advisory_xact_lock({ADVISORY_LOCK_ID});
             RETURN NEW;
         END $$;
         CREATE TRIGGER evidence_advisory_gate_trigger
             BEFORE INSERT ON request_record
             FOR EACH ROW EXECUTE FUNCTION evidence_advisory_gate();"
        ))
        .await;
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

    database
        .execute_unbounded_fixture_batch(
            "DROP TRIGGER evidence_advisory_gate_trigger ON request_record;
         DROP FUNCTION evidence_advisory_gate();",
        )
        .await;
    assert_eq!(
        cyder_database::metrics::count_ingested_request_record_markers(&database)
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
