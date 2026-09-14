use std::{
    io::{Read, Write},
    sync::{
        Condvar,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use cyder_object_store::{
    BackendKind, ObjectKey, ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation,
    ScanRequest, ScanSpace,
};
use flate2::{Compression, GzBuilder, read::GzDecoder};

use super::*;
use crate::service::artifact::{
    ArtifactCaptureOutcomeV4, ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactKindV4,
    ArtifactObjectCapacity, ArtifactPartialReasonV4, ArtifactRuntimeErrorClass,
    ArtifactRuntimeLifecycle, ArtifactS3MemoryAccount, ArtifactS3StreamWriteError,
    local::test_object_store,
};
use crate::service::lifecycle::{
    TASK_CATALOG, TaskFailureCategory, TaskId, TaskReporter, TaskState, TaskSupervisor,
};

const REQUEST_IDS: [&str; 8] = [
    "1f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "2f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "3f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "4f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "6f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "7f1cc9e5-12f7-45eb-a020-71a0b742fef5",
    "8f1cc9e5-12f7-45eb-a020-71a0b742fef5",
];

fn object_store_error(
    operation: ObjectStoreOperation,
    kind: ObjectStoreErrorKind,
) -> ObjectStoreError {
    ObjectStoreError::new(BackendKind::S3, operation, kind)
}

fn config() -> RequestArtifactConfig {
    RequestArtifactConfig {
        backend: crate::config::RequestArtifactBackendConfig::Local(
            crate::config::RequestArtifactLocalBackendConfig {
                min_free_bytes: 1,
                min_free_percent: 1,
                ..Default::default()
            },
        ),
        queue_capacity: 4,
        worker_concurrency: 1,
        max_buffered_plaintext_bytes: 1024 * 1024,
        completion_timeout_seconds: 30,
        shutdown_drain_timeout_seconds: 30,
        ..RequestArtifactConfig::default()
    }
}

fn root_fixture() -> (tempfile::TempDir, Arc<cyder_object_store::ObjectStore>) {
    let temp = tempfile::tempdir().unwrap();
    let root = test_object_store(&temp, temp.path().join("artifacts"));
    (temp, root)
}

fn writer_supervision() -> (Arc<TaskSupervisor>, TaskReporter) {
    let supervisor = TaskSupervisor::new();
    let mut writer = None;
    for entry in TASK_CATALOG {
        let reporter = supervisor
            .register(
                entry.task_id,
                entry.policy,
                entry.task_id == TaskId::RequestArtifactWriter,
            )
            .expect("fixed Artifact task should register");
        if entry.task_id == TaskId::RequestArtifactWriter {
            writer = Some(reporter);
        }
    }
    supervisor.seal().expect("fixed test catalog should seal");
    (
        supervisor,
        writer.expect("Artifact Writer reporter must be registered"),
    )
}

fn request(index: usize, body: Bytes) -> ArtifactCaptureRequestV4 {
    ArtifactCaptureRequestV4::try_new(
        REQUEST_IDS[index],
        ArtifactKindV4::DownstreamRequest,
        ArtifactContentTypeV4::Json,
        ArtifactContentEncodingV4::Identity,
        body,
        1_724_000_000_000 + index as i64,
    )
    .unwrap()
}

fn stream_request(index: usize) -> ArtifactStreamCaptureRequestV4 {
    ArtifactStreamCaptureRequestV4::try_new(
        REQUEST_IDS[index],
        ArtifactKindV4::UpstreamResponse,
        ArtifactContentTypeV4::Text,
        ArtifactContentEncodingV4::Identity,
        1_724_000_000_000 + index as i64,
    )
    .unwrap()
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    for _ in 0..500 {
        if predicate() {
            return;
        }
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(2)))
            .await
            .unwrap();
    }
    assert!(predicate(), "condition did not become true");
}

#[tokio::test]
async fn supervised_writer_reports_business_failure_recovery_and_owner_join() {
    let (_temp, root) = root_fixture();
    let (supervisor, reporter) = writer_supervision();
    let writer = ArtifactWriter::start_with_task_reporter(root, config(), reporter).await;
    supervisor
        .wait_for_startup()
        .await
        .expect("dispatcher run body should satisfy startup");

    assert_eq!(
        writer
            .capture(request(0, Bytes::from_static(b"supervised-success")))
            .resolve()
            .await
            .expect("capture handle should resolve")
            .capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    writer
        .shared
        .record_failure(ArtifactFailureCodeV4::WriterUnavailable);
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()].state,
        TaskState::Degraded
    );
    writer.shared.record_success();
    let recovered = supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()];
    assert_eq!(recovered.state, TaskState::Running);
    assert!(recovered.last_failure_at.is_some());
    assert_eq!(
        recovered
            .failure_counts
            .get(TaskFailureCategory::TickFailed),
        1
    );

    assert!(supervisor.request_stop());
    writer.close_and_drain().await;
    let stopped = supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()];
    assert_eq!(stopped.state, TaskState::Stopped);
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Closed
    );
}

#[tokio::test]
async fn supervised_writer_panic_marks_domain_degraded_before_terminal_classification() {
    let (supervisor, reporter) = writer_supervision();
    let shared = Arc::new(ArtifactWriterShared::new(
        &config(),
        false,
        Some(reporter.clone()),
    ));
    shared.apply_probe(Ok(None), true);

    supervise_dispatcher(
        async {
            panic!("Artifact dispatcher panic payload must remain private");
        },
        Arc::clone(&shared),
        Some(reporter),
    )
    .await;

    assert_eq!(
        shared.snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Degraded
    );
    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
    assert!(supervisor.subscribe_critical_fault().borrow().is_none());
}

#[tokio::test]
async fn supervised_writer_panic_during_stop_remains_degraded() {
    let (supervisor, reporter) = writer_supervision();
    let shared = Arc::new(ArtifactWriterShared::new(
        &config(),
        false,
        Some(reporter.clone()),
    ));
    shared.apply_probe(Ok(None), true);
    assert!(reporter.entered_run_body());
    assert!(supervisor.request_stop());

    supervise_dispatcher(
        async {
            panic!("Artifact dispatcher shutdown panic canary");
        },
        Arc::clone(&shared),
        Some(reporter),
    )
    .await;

    assert_eq!(
        shared.snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Degraded
    );
    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
}

#[tokio::test]
async fn supervised_writer_join_failure_is_terminal_degraded_without_restart() {
    let (_temp, root) = root_fixture();
    let (supervisor, reporter) = writer_supervision();
    let writer = ArtifactWriter::start_with_task_reporter(root, config(), reporter).await;
    supervisor
        .wait_for_startup()
        .await
        .expect("dispatcher run body should satisfy startup");

    writer.abort_dispatcher_for_test().await;
    writer.close_and_drain().await;

    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::JoinFailed));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::JoinFailed), 1);
    assert!(supervisor.subscribe_critical_fault().borrow().is_none());
}

struct BlockingHook {
    started: AtomicUsize,
    release: (Mutex<bool>, Condvar),
}

impl BlockingHook {
    fn new() -> Self {
        Self {
            started: AtomicUsize::new(0),
            release: (Mutex::new(false), Condvar::new()),
        }
    }

    async fn wait_started(&self) {
        while self.started.load(Ordering::SeqCst) == 0 {
            // Keep the paused Tokio runtime runnable while the dedicated
            // OS worker starts; parking here would auto-advance deadlines.
            tokio::task::yield_now().await;
            std::thread::yield_now();
        }
    }

    fn release(&self) {
        *self.release.0.lock().unwrap() = true;
        self.release.1.notify_all();
    }
}

impl ArtifactWorkerHook for BlockingHook {
    fn before_execute(&self) {
        self.started.fetch_add(1, Ordering::SeqCst);
        let mut released = self.release.0.lock().unwrap();
        while !*released {
            released = self.release.1.wait(released).unwrap();
        }
    }
}

struct PanicHook(AtomicBool);

impl ArtifactWorkerHook for PanicHook {
    fn before_execute(&self) {
        if !self.0.swap(true, Ordering::SeqCst) {
            panic!("injected Artifact worker panic");
        }
    }
}

struct FailStreamAppendHook;

impl ArtifactWorkerHook for FailStreamAppendHook {
    fn before_execute(&self) {}

    fn stream_failure(
        &self,
        operation: ArtifactStreamOperationKind,
    ) -> Option<ArtifactFailureCodeV4> {
        (operation == ArtifactStreamOperationKind::Append)
            .then_some(ArtifactFailureCodeV4::ObjectWriteFailed)
    }
}

#[tokio::test]
async fn successful_capture_returns_complete_manifest_and_releases_all_budgets() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    let body = Bytes::from_static(b"{\"hello\":\"world\"}");
    let retained = body.clone();
    let capture = request(0, body);
    assert_eq!(capture.body().as_ptr(), retained.as_ptr());

    let manifest = writer.capture(capture).resolve().await.unwrap();
    assert_eq!(
        manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert_eq!(manifest.original_size_bytes(), Some(retained.len() as i64));
    assert!(manifest.stored_size_bytes().is_some_and(|size| size > 0));
    assert!(manifest.content_sha256().is_some());
    assert!(manifest.object_sha256().is_some());

    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.queue_depth == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
            && snapshot.in_flight == 0
    })
    .await;
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.success_total, 1);
    assert_eq!(snapshot.failure_total, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn stream_batches_are_ordered_single_member_and_idle_session_releases_worker() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(Arc::clone(&root), config()).await;
    let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
    assert!(session.is_active());
    let batches = [
        Bytes::from_static(b"data: first\r\n\r\n"),
        Bytes::from_static(b":comment\n"),
        Bytes::from_static(b"data: second\n\n"),
    ];
    for batch in &batches {
        session.try_append(batch.clone()).unwrap();
    }
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.queue_depth == 0
            && snapshot.in_flight == 0
            && snapshot.buffered_plaintext_bytes == 0
    })
    .await;
    let active = writer.runtime_snapshot();
    assert_eq!(active.active_stream_sessions, 1);
    assert!(active.stream_disk_reserved_bytes > 0);

    let finite = writer.capture(request(1, Bytes::from_static(b"finite while stream idle")));
    assert_eq!(
        finite.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );

    session.finish(ArtifactStreamFinalOutcomeV4::Complete);
    let manifest = handle.resolve().await.unwrap();
    assert_eq!(
        manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    let expected = batches.concat();
    assert_eq!(manifest.original_size_bytes(), Some(expected.len() as i64));
    let final_key = super::super::local::LocalFinalObjectKeyV1::for_request(
        RequestRecordId::parse(REQUEST_IDS[0]).unwrap(),
        ArtifactKindV4::UpstreamResponse,
    );
    let mut decoder = GzDecoder::new(
        root.open_reader_blocking(&ObjectKey::parse(final_key.object_key().as_str()).unwrap())
            .unwrap(),
    );
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).unwrap();
    assert_eq!(decoded, expected);

    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 0
            && snapshot.queued_stream_batches == 0
            && snapshot.buffered_stream_batch_bytes == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.stream_disk_reserved_bytes == 0
            && snapshot.disk_reserved_bytes == 0
            && snapshot.in_flight == 0
    })
    .await;
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.stream_complete_total, 1);
    assert_eq!(snapshot.stream_partial_total, 0);
    assert_eq!(snapshot.stream_failed_total, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn two_workers_interleave_stream_batches_and_finite_capture_without_reordering() {
    let (_temp, root) = root_fixture();
    let mut test_config = config();
    test_config.queue_capacity = 16;
    test_config.worker_concurrency = 2;
    let writer = ArtifactWriter::start(Arc::clone(&root), test_config).await;
    let (mut first, first_handle) = writer.start_stream(stream_request(0)).into_parts();
    let (mut second, second_handle) = writer.start_stream(stream_request(1)).into_parts();
    first.try_append(Bytes::from_static(b"first-a|")).unwrap();
    second.try_append(Bytes::from_static(b"second-a|")).unwrap();
    first.try_append(Bytes::from_static(b"first-b")).unwrap();
    second.try_append(Bytes::from_static(b"second-b")).unwrap();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.queue_depth == 0 && snapshot.in_flight == 0
    })
    .await;
    let active = writer.runtime_snapshot();
    assert_eq!(active.active_stream_sessions, 2);
    assert_eq!(active.active_stream_sessions_high_water, 2);

    assert_eq!(
        writer
            .capture(request(2, Bytes::from_static(b"finite")))
            .resolve()
            .await
            .unwrap()
            .capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    first.finish(ArtifactStreamFinalOutcomeV4::Complete);
    second.finish(ArtifactStreamFinalOutcomeV4::Complete);
    assert_eq!(
        first_handle.resolve().await.unwrap().original_size_bytes(),
        Some(15)
    );
    assert_eq!(
        second_handle.resolve().await.unwrap().original_size_bytes(),
        Some(17)
    );

    for (index, expected) in [
        (0, b"first-a|first-b".as_slice()),
        (1, b"second-a|second-b"),
    ] {
        let key = super::super::local::LocalFinalObjectKeyV1::for_request(
            RequestRecordId::parse(REQUEST_IDS[index]).unwrap(),
            ArtifactKindV4::UpstreamResponse,
        );
        let mut decoder = GzDecoder::new(
            root.open_reader_blocking(&ObjectKey::parse(key.object_key().as_str()).unwrap())
                .unwrap(),
        );
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).unwrap();
        assert_eq!(decoded, expected);
    }
    wait_until(|| writer.runtime_snapshot().active_stream_sessions == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn all_planned_partial_reasons_finalize_readable_zero_byte_prefixes() {
    let (_temp, root) = root_fixture();
    let mut test_config = config();
    test_config.queue_capacity = 16;
    test_config.worker_concurrency = 2;
    let writer = ArtifactWriter::start(root, test_config).await;

    let mut handles = Vec::new();
    for (index, reason) in ArtifactPartialReasonV4::ALL.into_iter().enumerate() {
        let (session, handle) = writer.start_stream(stream_request(index)).into_parts();
        session.finish(ArtifactStreamFinalOutcomeV4::Partial(reason));
        handles.push((reason, handle));
    }
    for (reason, handle) in handles {
        let manifest = handle.resolve().await.unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV4::Partial
        );
        assert_eq!(manifest.partial_reason(), Some(reason));
        assert_eq!(manifest.original_size_bytes(), Some(0));
        assert!(manifest.stored_size_bytes().is_some_and(|bytes| bytes > 0));
    }
    wait_until(|| writer.runtime_snapshot().active_stream_sessions == 0).await;
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.stream_partial_total, 7);
    for reason in ArtifactPartialReasonV4::ALL {
        assert_eq!(snapshot.stream_partial_by_reason.get(&reason), Some(&1));
    }
    assert_eq!(snapshot.stream_disk_reserved_bytes, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn stream_queue_capacity_failure_preserves_prior_prefix_as_partial() {
    let (_temp, root) = root_fixture();
    let mut test_config = config();
    test_config.queue_capacity = 1;
    let hook = Arc::new(BlockingHook::new());
    let writer = ArtifactWriter::start_inner(root, test_config, None, hook.clone()).await;
    let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
    hook.wait_started().await;
    session
        .try_append(Bytes::from_static(b"data: retained\n\n"))
        .unwrap();
    let error = session
        .try_append(Bytes::from_static(b"data: rejected\n\n"))
        .unwrap_err();
    assert_eq!(
        error.partial_reason(),
        ArtifactPartialReasonV4::CaptureCapacityExhausted
    );
    assert_eq!(
        error.failure_code(),
        ArtifactFailureCodeV4::ItemCapacityExhausted
    );
    session.finish(ArtifactStreamFinalOutcomeV4::Complete);
    hook.release();
    let manifest = handle.resolve().await.unwrap();
    assert_eq!(
        manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Partial
    );
    assert_eq!(
        manifest.partial_reason(),
        Some(ArtifactPartialReasonV4::CaptureCapacityExhausted)
    );
    assert_eq!(manifest.original_size_bytes(), Some(16));
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 0
            && snapshot.queue_depth == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn proxy_stream_admission_waits_for_capacity_and_preserves_complete_body() {
    let (_temp, root) = root_fixture();
    let mut test_config = config();
    test_config.queue_capacity = 1;
    let hook = Arc::new(BlockingHook::new());
    let writer = ArtifactWriter::start_inner(root, test_config, None, hook.clone()).await;
    let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
    hook.wait_started().await;
    session
        .try_append(Bytes::from_static(b"data: first\n\n"))
        .unwrap();
    wait_until(|| writer.runtime_snapshot().queue_depth == 1).await;

    let completion = tokio::spawn(async move {
        session
            .append_when_available(Bytes::from_static(b"data: second\n\n"))
            .await
            .unwrap();
        session.finish(ArtifactStreamFinalOutcomeV4::Complete);
        handle.resolve().await.unwrap()
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(!completion.is_finished());
    assert_eq!(writer.runtime_snapshot().queue_depth, 1);

    hook.release();
    let manifest = completion.await.unwrap();
    assert_eq!(
        manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert_eq!(manifest.original_size_bytes(), Some(27));
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 0
            && snapshot.queue_depth == 0
            && snapshot.buffered_plaintext_bytes == 0
    })
    .await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn stream_plaintext_failure_is_immediate_and_injected_write_failure_is_typed() {
    let (_temp, root) = root_fixture();
    let mut test_config = config();
    test_config.max_buffered_plaintext_bytes = 4;
    let writer = ArtifactWriter::start(root, test_config).await;
    let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
    let error = session
        .try_append(Bytes::from_static(b"12345"))
        .unwrap_err();
    assert_eq!(
        error.partial_reason(),
        ArtifactPartialReasonV4::CaptureCapacityExhausted
    );
    assert_eq!(
        error.failure_code(),
        ArtifactFailureCodeV4::ByteCapacityExhausted
    );
    session.finish(ArtifactStreamFinalOutcomeV4::Complete);
    let manifest = handle.resolve().await.unwrap();
    assert_eq!(
        manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Partial
    );
    assert_eq!(manifest.original_size_bytes(), Some(0));
    wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
    writer.close_and_drain().await;

    let (_temp, root) = root_fixture();
    let writer =
        ArtifactWriter::start_inner(root, config(), None, Arc::new(FailStreamAppendHook)).await;
    let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
    session.try_append(Bytes::from_static(b"write")).unwrap();
    assert_eq!(
        handle.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::ObjectWriteFailed)
    );
    assert_eq!(writer.runtime_snapshot().stream_disk_reserved_bytes, 0);
    assert_eq!(writer.runtime_snapshot().disk_reserved_bytes, 0);
    writer.probe_and_recover().await;
    assert!(writer.runtime_snapshot().accepting);
    let terminal_error = session.try_append(Bytes::new()).unwrap_err();
    assert_eq!(
        terminal_error.partial_reason(),
        ArtifactPartialReasonV4::CaptureStorageInterrupted
    );
    assert_eq!(
        terminal_error.failure_code(),
        ArtifactFailureCodeV4::WriterUnavailable
    );
    assert!(writer.runtime_snapshot().accepting);
    drop(session);
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn stream_disk_growth_failure_happens_before_batch_acceptance() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    let (mut session, handle) = writer.start_stream(stream_request(0)).into_parts();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.queue_depth == 0 && snapshot.in_flight == 0
    })
    .await;
    writer.shared.set_capacity_for_test(ArtifactObjectCapacity {
        total_bytes: 1_000,
        free_bytes: 40,
    });
    let error = session.try_append(Bytes::from_static(b"x")).unwrap_err();
    assert_eq!(
        error.partial_reason(),
        ArtifactPartialReasonV4::CaptureStorageInterrupted
    );
    assert_eq!(
        error.failure_code(),
        ArtifactFailureCodeV4::DiskReserveExhausted
    );
    session.finish(ArtifactStreamFinalOutcomeV4::Complete);
    let manifest = handle.resolve().await.unwrap();
    assert_eq!(
        manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Partial
    );
    assert_eq!(manifest.original_size_bytes(), Some(0));
    wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn stream_conflict_and_missing_staging_finalize_fail_typed_and_release_resources() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(Arc::clone(&root), config()).await;
    let (mut first, first_handle) = writer.start_stream(stream_request(0)).into_parts();
    first.try_append(Bytes::from_static(b"stable")).unwrap();
    first.finish(ArtifactStreamFinalOutcomeV4::Complete);
    assert_eq!(
        first_handle.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );

    let (mut conflict, conflict_handle) = writer.start_stream(stream_request(0)).into_parts();
    conflict.try_append(Bytes::from_static(b"changed")).unwrap();
    conflict.finish(ArtifactStreamFinalOutcomeV4::Complete);
    assert_eq!(
        conflict_handle.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::ObjectConflict)
    );
    wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
    assert!(!writer.runtime_snapshot().accepting);
    writer.close_and_drain().await;

    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(Arc::clone(&root), config()).await;
    let (mut missing, missing_handle) = writer.start_stream(stream_request(1)).into_parts();
    missing
        .try_append(Bytes::from_static(b"finalize without staging"))
        .unwrap();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.queue_depth == 0 && snapshot.in_flight == 0
    })
    .await;
    let staging_key = root
        .scan_blocking(ScanRequest::try_new(ScanSpace::Staging, None, None, 32).unwrap())
        .unwrap()
        .entries
        .into_iter()
        .find_map(|entry| {
            entry
                .staging_key()
                .filter(|key| key.as_str().contains(REQUEST_IDS[1]))
                .cloned()
        })
        .expect("active stream staging should be discoverable");
    root.delete_staging_blocking(&staging_key).unwrap();
    missing.finish(ArtifactStreamFinalOutcomeV4::Complete);
    assert_eq!(
        missing_handle.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::ObjectFinalizeFailed)
    );
    wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test(start_paused = true)]
async fn stream_completion_timeout_starts_only_when_terminal_is_requested() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let mut writer_config = config();
    writer_config.completion_timeout_seconds = 120;
    let writer = ArtifactWriter::start_inner(root, writer_config, None, hook.clone()).await;
    let (session, handle) = writer.start_stream(stream_request(0)).into_parts();
    hook.wait_started().await;
    tokio::time::advance(Duration::from_secs(121)).await;
    assert_eq!(
        writer.runtime_snapshot().active_stream_sessions,
        1,
        "an open stream has no completion deadline"
    );
    session.finish(ArtifactStreamFinalOutcomeV4::Complete);
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(121)).await;
    assert_eq!(
        handle.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::CompletionTimeout)
    );
    hook.release();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 0
            && snapshot.disk_reserved_bytes == 0
            && snapshot.buffered_plaintext_bytes == 0
    })
    .await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn stream_worker_panic_resolves_once_and_unwinds_session_reservations() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(PanicHook(AtomicBool::new(false)));
    let writer = ArtifactWriter::start_inner(root, config(), None, hook).await;
    let (session, handle) = writer.start_stream(stream_request(0)).into_parts();
    assert_eq!(
        handle.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::WriterUnavailable)
    );
    drop(session);
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 0
            && snapshot.disk_reserved_bytes == 0
            && snapshot.buffered_plaintext_bytes == 0
    })
    .await;
    assert_eq!(writer.runtime_snapshot().stream_failed_total, 1);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn dropped_stream_aborts_once_and_forced_shutdown_releases_idle_session_resources() {
    let (_temp, root) = root_fixture();
    let mut test_config = config();
    test_config.shutdown_drain_timeout_seconds = 1;
    let writer = ArtifactWriter::start(root, test_config).await;
    let (mut dropped, dropped_handle) = writer.start_stream(stream_request(0)).into_parts();
    dropped
        .try_append(Bytes::from_static(b"data: abandoned\n\n"))
        .unwrap();
    drop(dropped);
    let dropped_manifest = dropped_handle.resolve().await.unwrap();
    assert_eq!(
        dropped_manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Failed
    );
    assert_eq!(
        dropped_manifest.failure_code(),
        Some(ArtifactFailureCodeV4::WriterUnavailable)
    );

    let (idle, idle_handle) = writer.start_stream(stream_request(1)).into_parts();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.active_stream_sessions == 1 && snapshot.queue_depth == 0 && snapshot.in_flight == 0
    })
    .await;
    writer.close_and_drain().await;
    let idle_manifest = idle_handle.resolve().await.unwrap();
    assert_eq!(
        idle_manifest.capture_outcome(),
        ArtifactCaptureOutcomeV4::Failed
    );
    assert_eq!(
        idle_manifest.failure_code(),
        Some(ArtifactFailureCodeV4::ShutdownInterrupted)
    );
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.active_stream_sessions, 0);
    assert_eq!(snapshot.stream_disk_reserved_bytes, 0);
    assert_eq!(snapshot.disk_reserved_bytes, 0);
    drop(idle);
    assert_eq!(writer.runtime_snapshot().stream_failed_total, 2);
}

#[tokio::test]
async fn plaintext_reservation_is_immediate_exact_shrinkable_and_drop_released() {
    let (_temp, root) = root_fixture();
    let mut writer_config = config();
    writer_config.max_buffered_plaintext_bytes = 10;
    let writer = ArtifactWriter::start(root, writer_config).await;

    let mut decoded_limit_reservation = writer
        .try_reserve_plaintext(10)
        .expect("decoded hard-limit reservation should fit exactly");
    assert_eq!(decoded_limit_reservation.reserved_bytes(), 10);
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 10);
    assert_eq!(
        writer.try_reserve_plaintext(1).unwrap_err(),
        ArtifactFailureCodeV4::ByteCapacityExhausted
    );

    decoded_limit_reservation
        .shrink_to(6)
        .expect("completed decode should release unused plaintext immediately");
    assert_eq!(decoded_limit_reservation.reserved_bytes(), 6);
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 6);
    assert_eq!(
        decoded_limit_reservation.shrink_to(7),
        Err(ArtifactPlaintextReservationError::CannotGrow)
    );
    drop(decoded_limit_reservation);
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 0);
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_high_water, 10);
    let shutdown_reservation = writer.try_reserve_plaintext(4).unwrap();
    writer.close_and_drain().await;
    let shutdown_manifest = writer
        .capture_with_plaintext_reservation(
            request(0, Bytes::from_static(b"four")),
            shutdown_reservation,
        )
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        shutdown_manifest.failure_code(),
        Some(ArtifactFailureCodeV4::WriterUnavailable)
    );
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 0);
}

#[tokio::test]
async fn rejected_plaintext_reservations_record_failure_telemetry_exactly_once() {
    let (_temp, root) = root_fixture();
    let mut writer_config = config();
    writer_config.max_buffered_plaintext_bytes = 4;
    let writer = ArtifactWriter::start(root, writer_config).await;

    let reservation = writer
        .try_reserve_plaintext(4)
        .expect("the exact shared plaintext budget should be reservable");
    assert_eq!(
        writer.try_reserve_plaintext(1).unwrap_err(),
        ArtifactFailureCodeV4::ByteCapacityExhausted
    );
    let capacity_snapshot = writer.runtime_snapshot();
    assert_eq!(capacity_snapshot.failure_total, 1);
    assert_eq!(
        capacity_snapshot.failures_by_reason[&ArtifactFailureCodeV4::ByteCapacityExhausted],
        1
    );
    assert!(capacity_snapshot.last_error_at.is_some());

    drop(reservation);
    writer.close_and_drain().await;
    assert_eq!(
        writer.try_reserve_plaintext(1).unwrap_err(),
        ArtifactFailureCodeV4::WriterUnavailable
    );
    let closed_snapshot = writer.runtime_snapshot();
    assert_eq!(closed_snapshot.failure_total, 2);
    assert_eq!(
        closed_snapshot.failures_by_reason[&ArtifactFailureCodeV4::ByteCapacityExhausted],
        1
    );
    assert_eq!(
        closed_snapshot.failures_by_reason[&ArtifactFailureCodeV4::WriterUnavailable],
        1
    );
    assert!(closed_snapshot.last_error_at.is_some());
}

#[tokio::test]
async fn plaintext_reservation_transfers_to_capture_without_double_counting() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let mut writer_config = config();
    writer_config.max_buffered_plaintext_bytes = 10;
    let writer = ArtifactWriter::start_inner(root, writer_config, None, hook.clone()).await;
    let mut reservation = writer
        .try_reserve_plaintext(10)
        .expect("decoded hard-limit reservation should fit");
    reservation
        .shrink_to(8)
        .expect("actual decoded size should shrink the reservation");

    let handle = writer.capture_with_plaintext_reservation(
        request(0, Bytes::from_static(b"12345678")),
        reservation,
    );
    hook.wait_started().await;
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.buffered_plaintext_bytes, 8);
    assert_eq!(snapshot.buffered_plaintext_high_water, 10);

    hook.release();
    assert_eq!(
        handle.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    wait_until(|| writer.runtime_snapshot().buffered_plaintext_bytes == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn plaintext_reservation_rejects_double_transfer_and_cross_writer_transfer() {
    let (_first_temp, first_root) = root_fixture();
    let first = ArtifactWriter::start(first_root, config()).await;
    let mut reservation = first.try_reserve_plaintext(4).unwrap();
    let transfer = reservation
        .transfer_to(&first.shared)
        .expect("first transfer should succeed");
    assert!(matches!(
        reservation.transfer_to(&first.shared),
        Err(ArtifactPlaintextReservationError::AlreadyTransferred)
    ));
    drop(transfer);
    assert_eq!(first.runtime_snapshot().buffered_plaintext_bytes, 0);

    let (_second_temp, second_root) = root_fixture();
    let second = ArtifactWriter::start(second_root, config()).await;
    let reservation = first.try_reserve_plaintext(4).unwrap();
    let manifest = second
        .capture_with_plaintext_reservation(request(1, Bytes::from_static(b"four")), reservation)
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        manifest.failure_code(),
        Some(ArtifactFailureCodeV4::WriterUnavailable)
    );
    assert_eq!(first.runtime_snapshot().buffered_plaintext_bytes, 0);
    assert_eq!(second.runtime_snapshot().buffered_plaintext_bytes, 0);
    first.close_and_drain().await;
    second.close_and_drain().await;
}

#[tokio::test]
async fn item_and_plaintext_admission_are_immediate_bounded_and_raii_released() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let mut writer_config = config();
    writer_config.queue_capacity = 1;
    writer_config.max_buffered_plaintext_bytes = 10;
    let writer = ArtifactWriter::start_inner(root, writer_config, None, hook.clone()).await;

    let first = writer.capture(request(0, Bytes::from_static(b"12345678")));
    hook.wait_started().await;
    let second = writer.capture(request(1, Bytes::from_static(b"x")));
    let external_reservation = writer.try_reserve_plaintext(1).unwrap();
    let item_rejected = writer.capture_with_plaintext_reservation(
        request(2, Bytes::from_static(b"y")),
        external_reservation,
    );
    let item_manifest = item_rejected.resolve().await.unwrap();
    assert_eq!(
        item_manifest.failure_code(),
        Some(ArtifactFailureCodeV4::ItemCapacityExhausted)
    );
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 9);

    hook.release();
    assert_eq!(
        first.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert_eq!(
        second.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    wait_until(|| writer.runtime_snapshot().buffered_plaintext_bytes == 0).await;
    writer.close_and_drain().await;

    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let mut writer_config = config();
    writer_config.queue_capacity = 2;
    writer_config.max_buffered_plaintext_bytes = 10;
    let writer = ArtifactWriter::start_inner(root, writer_config, None, hook.clone()).await;
    let first = writer.capture(request(3, Bytes::from_static(b"12345678")));
    hook.wait_started().await;
    let byte_rejected = writer.capture(request(4, Bytes::from_static(b"12345678")));
    assert_eq!(
        byte_rejected.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::ByteCapacityExhausted)
    );
    hook.release();
    let _ = first.resolve().await.unwrap();
    wait_until(|| writer.runtime_snapshot().buffered_plaintext_bytes == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn waiting_finite_captures_account_bytes_bound_waiters_and_release_on_cancel() {
    let (_temp, root) = root_fixture();
    let mut writer_config = config();
    writer_config.queue_capacity = 2;
    writer_config.max_buffered_plaintext_bytes = 8;
    let writer = ArtifactWriter::start(root, writer_config).await;
    let capacity = writer.hold_queue_capacity_for_test().await;

    let mut waiting = Box::pin(
        writer.capture_when_available_inner(request(0, Bytes::from_static(b"12345678")), None),
    );
    assert!(futures::poll!(&mut waiting).is_pending());
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 8);
    let rejected = writer
        .capture_when_available_inner(request(1, Bytes::from_static(b"x")), None)
        .await
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        rejected.failure_code(),
        Some(ArtifactFailureCodeV4::ByteCapacityExhausted)
    );

    let mut empty = Box::pin(writer.capture_when_available_inner(request(2, Bytes::new()), None));
    assert!(futures::poll!(&mut empty).is_pending());
    let rejected = writer
        .capture_when_available_inner(request(3, Bytes::new()), None)
        .await
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        rejected.failure_code(),
        Some(ArtifactFailureCodeV4::ItemCapacityExhausted)
    );
    drop(waiting);
    drop(empty);
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 0);

    // A supplied reservation is neither duplicated nor released while waiting.
    let reservation = writer.try_reserve_plaintext(8).unwrap();
    let mut reserved = Box::pin(writer.capture_when_available_inner(
        request(4, Bytes::from_static(b"12345678")),
        Some(reservation),
    ));
    assert!(futures::poll!(&mut reserved).is_pending());
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 8);
    drop(capacity);
    assert_eq!(
        reserved.await.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert!(writer.close_and_drain().await.completed);
    assert_eq!(writer.runtime_snapshot().buffered_plaintext_bytes, 0);
}

#[tokio::test]
async fn proxy_admission_waits_for_bounded_queue_capacity_without_expanding_it() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let mut writer_config = config();
    writer_config.queue_capacity = 1;
    let writer =
        Arc::new(ArtifactWriter::start_inner(root, writer_config, None, hook.clone()).await);

    let first = writer.capture(request(0, Bytes::from_static(b"first")));
    hook.wait_started().await;
    let second = writer.capture(request(1, Bytes::from_static(b"second")));
    wait_until(|| writer.runtime_snapshot().queue_depth == 1).await;

    let waiting_writer = Arc::clone(&writer);
    let third = tokio::spawn(async move {
        waiting_writer
            .capture_when_available_inner(request(2, Bytes::from_static(b"third")), None)
            .await
            .resolve()
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(!third.is_finished());
    assert_eq!(writer.runtime_snapshot().queue_depth, 1);

    hook.release();
    assert_eq!(
        first.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert_eq!(
        second.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert_eq!(
        third.await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    wait_until(|| writer.runtime_snapshot().queue_depth == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn disk_reservation_fail_closes_then_explicit_probe_recovers_only_new_requests() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    writer.shared.set_capacity_for_test(ArtifactObjectCapacity {
        total_bytes: 1_000,
        free_bytes: 40,
    });
    let rejected = writer.capture(request(0, Bytes::from(vec![1_u8; 100])));
    assert_eq!(
        rejected.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::DiskReserveExhausted)
    );
    assert!(!writer.runtime_snapshot().accepting);

    writer.probe_and_recover().await;
    assert!(writer.runtime_snapshot().accepting);
    let recovered = writer.capture(request(1, Bytes::from_static(b"new request")));
    assert_eq!(
        recovered.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert!(writer.runtime_snapshot().last_recovery_at.is_some());
    writer.close_and_drain().await;
}

#[tokio::test]
async fn concurrent_disk_reservations_never_oversell_cached_free_space() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let writer = ArtifactWriter::start_inner(root, config(), None, hook.clone()).await;
    writer.shared.set_capacity_for_test(ArtifactObjectCapacity {
        total_bytes: 1_000,
        free_bytes: 300,
    });
    let first = writer.capture(request(0, Bytes::from(vec![1_u8; 100])));
    hook.wait_started().await;
    let second = writer.capture(request(1, Bytes::from(vec![2_u8; 100])));
    let rejected = writer.capture(request(2, Bytes::from(vec![3_u8; 100])));
    assert_eq!(
        rejected.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::DiskReserveExhausted)
    );
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.disk_reserved_bytes, 264);
    assert_eq!(snapshot.disk_reserved_high_water, 264);
    assert!(snapshot.disk_reserved_bytes <= 300 - snapshot.disk_free_threshold_bytes);

    hook.release();
    assert_eq!(
        first.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert_eq!(
        second.resolve().await.unwrap().capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    wait_until(|| writer.runtime_snapshot().disk_reserved_bytes == 0).await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn low_disk_at_start_keeps_process_alive_but_writer_degraded_and_not_accepting() {
    let (_temp, root) = root_fixture();
    let mut writer_config = config();
    writer_config.local_backend_mut().unwrap().min_free_bytes = u64::MAX;
    let writer = ArtifactWriter::start(root, writer_config).await;
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.lifecycle, ArtifactRuntimeLifecycle::Degraded);
    assert!(!snapshot.accepting);
    let manifest = writer
        .capture(request(0, Bytes::from_static(b"not admitted")))
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        manifest.failure_code(),
        Some(ArtifactFailureCodeV4::WriterUnavailable)
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn existing_final_is_idempotent_for_same_bytes_and_conflict_for_different_bytes() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    let first = writer
        .capture(request(0, Bytes::from_static(b"stable")))
        .resolve()
        .await
        .unwrap();
    let reused = writer
        .capture(request(0, Bytes::from_static(b"stable")))
        .resolve()
        .await
        .unwrap();
    assert_eq!(first.object_sha256(), reused.object_sha256());
    assert_eq!(reused.capture_outcome(), ArtifactCaptureOutcomeV4::Complete);

    let conflict = writer
        .capture(request(0, Bytes::from_static(b"changed")))
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        conflict.failure_code(),
        Some(ArtifactFailureCodeV4::ObjectConflict)
    );
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.in_flight == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    assert_eq!(writer.runtime_snapshot().success_total, 2);
    assert!(!writer.runtime_snapshot().accepting);
    writer.close_and_drain().await;
}

#[tokio::test(start_paused = true)]
async fn timeout_freezes_once_and_late_worker_only_releases_resources() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let mut writer_config = config();
    writer_config.completion_timeout_seconds = 120;
    let writer = ArtifactWriter::start_inner(root, writer_config, None, hook.clone()).await;
    let handle = writer.capture(request(0, Bytes::from_static(b"slow")));
    hook.wait_started().await;
    let queued = writer.capture(request(1, Bytes::from_static(b"queued behind slow")));

    tokio::time::advance(Duration::from_secs(121)).await;
    let manifest = handle.resolve().await.unwrap();
    assert_eq!(
        manifest.failure_code(),
        Some(ArtifactFailureCodeV4::CompletionTimeout)
    );
    assert_eq!(
        queued.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::CompletionTimeout),
        "completion timeout starts at admission, not worker start"
    );
    hook.release();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.in_flight == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    assert_eq!(writer.runtime_snapshot().success_total, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn worker_panic_returns_typed_failure_and_unwinds_every_reservation() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(PanicHook(AtomicBool::new(false)));
    let writer = ArtifactWriter::start_inner(root, config(), None, hook).await;
    let manifest = writer
        .capture(request(0, Bytes::from_static(b"panic")))
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        manifest.failure_code(),
        Some(ArtifactFailureCodeV4::WriterUnavailable)
    );
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.in_flight == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    writer.close_and_drain().await;
}

#[tokio::test(start_paused = true)]
async fn shutdown_timeout_freezes_running_and_queued_handles_without_leaking_budgets() {
    let (_temp, root) = root_fixture();
    let hook = Arc::new(BlockingHook::new());
    let (supervisor, reporter) = writer_supervision();
    let mut writer_config = config();
    writer_config.completion_timeout_seconds = 360;
    writer_config.shutdown_drain_timeout_seconds = 120;
    let writer = Arc::new(
        ArtifactWriter::start_inner(root, writer_config, Some(reporter), hook.clone()).await,
    );
    let running = writer.capture(request(0, Bytes::from_static(b"running")));
    hook.wait_started().await;
    let queued = writer.capture(request(1, Bytes::from_static(b"queued")));

    let shutdown_writer = Arc::clone(&writer);
    let shutdown = tokio::spawn(async move { shutdown_writer.close_and_drain().await });
    while writer.runtime_snapshot().lifecycle != ArtifactRuntimeLifecycle::Draining {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(Duration::from_secs(121)).await;
    let report = shutdown.await.unwrap();
    assert!(!report.completed);
    assert_eq!(report.completed_count, 0);
    assert!(report.timed_out);
    assert_eq!(report.aborted, 1);
    assert!(report.unfinished >= 1);
    assert_eq!(
        running.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::ShutdownInterrupted)
    );
    assert_eq!(
        queued.resolve().await.unwrap().failure_code(),
        Some(ArtifactFailureCodeV4::ShutdownInterrupted)
    );
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Draining,
        "a timed-out owner-retained dispatcher must remain STOPPING"
    );
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()].state,
        TaskState::Stopping
    );
    hook.release();
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.in_flight == 0
            && snapshot.queue_depth == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Draining,
        "releasing the blocking operation does not replace the owner's required Join"
    );
    let repeated = writer
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert!(repeated.completed);
    assert_eq!(repeated.completed_count, 1);
    assert_eq!(repeated.unfinished, 0);
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Closed
    );
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestArtifactWriter.index()].state,
        TaskState::Stopped
    );
}

#[test]
fn timed_out_blocking_write_does_not_hold_tokio_runtime_shutdown() {
    let hook = Arc::new(BlockingHook::new());
    let worker_hook = Arc::clone(&hook);
    let (exited_sender, exited_receiver) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let (_temp, root) = root_fixture();
            let mut writer_config = config();
            writer_config.completion_timeout_seconds = 360;
            writer_config.shutdown_drain_timeout_seconds = 0;
            let writer =
                ArtifactWriter::start_inner(root, writer_config, None, worker_hook.clone()).await;
            let _running = writer.capture(request(0, Bytes::from_static(b"blocked")));
            worker_hook.wait_started().await;
            writer.close_and_drain().await;
        });
        drop(runtime);
        let _ = exited_sender.send(());
    });

    let exited = exited_receiver.recv_timeout(Duration::from_secs(1)).is_ok();
    hook.release();
    assert!(
        exited,
        "Artifact I/O past its deadline must not keep Tokio runtime shutdown alive"
    );
}

#[tokio::test]
async fn dropping_capture_handle_does_not_cancel_or_duplicate_the_business_write() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    drop(writer.capture(request(0, Bytes::from_static(b"cancelled waiter"))));
    wait_until(|| {
        let snapshot = writer.runtime_snapshot();
        snapshot.success_total == 1
            && snapshot.in_flight == 0
            && snapshot.buffered_plaintext_bytes == 0
            && snapshot.disk_reserved_bytes == 0
    })
    .await;
    assert_eq!(writer.runtime_snapshot().failure_total, 0);
    writer.close_and_drain().await;
}

#[test]
fn gzip_reservation_bound_and_free_threshold_use_checked_conservative_arithmetic() {
    for size in [0, 1, 16_384, 1024 * 1024, 512 * 1024 * 1024] {
        assert!(gzip_worst_case_reservation(size).unwrap() >= size as u64 + 18);
    }
    let mut value = 0x1234_5678_u32;
    let incompressible = (0..2 * 1024 * 1024)
        .map(|_| {
            value ^= value << 13;
            value ^= value >> 17;
            value ^= value << 5;
            value as u8
        })
        .collect::<Vec<_>>();
    let mut encoder = GzBuilder::new()
        .mtime(0)
        .operating_system(255)
        .write(Vec::new(), Compression::new(6));
    encoder.write_all(&incompressible).unwrap();
    let stored = encoder.finish().unwrap();
    assert!(stored.len() as u64 <= gzip_worst_case_reservation(incompressible.len()).unwrap());
    assert_eq!(free_threshold(1_001, 1, 5), Some(51));
    assert_eq!(free_threshold(1_000, 100, 5), Some(100));
    assert_eq!(free_threshold(u64::MAX, 1, 50), None);
}

#[test]
fn unbounded_backend_probe_accepts_without_synthetic_disk_arithmetic() {
    let shared = Arc::new(ArtifactWriterShared::new(&config(), false, None));
    shared.apply_probe(Ok(None), true);
    let snapshot = shared.snapshot();
    assert_eq!(snapshot.lifecycle, ArtifactRuntimeLifecycle::Open);
    assert!(snapshot.accepting);
    assert_eq!(snapshot.disk_free_bytes, None);
    assert_eq!(snapshot.disk_free_threshold_bytes, 0);

    let reservation = shared.try_reserve_disk(u64::MAX).unwrap();
    assert!(!reservation.bounded);
    assert_eq!(shared.snapshot().disk_reserved_bytes, 0);
    drop(reservation);
    assert_eq!(shared.snapshot().disk_reserved_bytes, 0);
    assert_eq!(shared.validate_worker_probe(None), Ok(()));
}

#[tokio::test]
async fn backend_error_counters_are_low_cardinality_and_degrade_only_storage_failures() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    let timeout = object_store_error(
        ObjectStoreOperation::FinishWrite,
        ObjectStoreErrorKind::Timeout,
    );
    writer.record_backend_error(timeout);
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.lifecycle, ArtifactRuntimeLifecycle::Degraded);
    assert!(!snapshot.accepting);
    assert_eq!(
        snapshot.backend_errors_by_class[&ArtifactRuntimeErrorClass::Timeout],
        1
    );
    assert_eq!(
        snapshot.last_backend_error_class,
        Some(ArtifactRuntimeErrorClass::Timeout)
    );
    writer.close_and_drain().await;

    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    let missing = object_store_error(
        ObjectStoreOperation::OpenRead,
        ObjectStoreErrorKind::NotFound,
    );
    writer.record_backend_error(missing);
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.lifecycle, ArtifactRuntimeLifecycle::Open);
    assert!(snapshot.accepting);
    assert_eq!(
        snapshot.backend_errors_by_class[&ArtifactRuntimeErrorClass::NotFound],
        1
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn object_store_errors_map_to_backend_neutral_failure_codes_and_runtime_health() {
    let (_temp, root) = root_fixture();
    let writer = ArtifactWriter::start(root, config()).await;
    let timeout = object_store_error(
        ObjectStoreOperation::FinishWrite,
        ObjectStoreErrorKind::Timeout,
    );
    assert_eq!(
        map_s3_stream_write_error(&writer.shared, ArtifactS3StreamWriteError::Store(timeout)),
        ArtifactFailureCodeV4::ObjectWriteFailed
    );
    let conflict = object_store_error(
        ObjectStoreOperation::FinishWrite,
        ObjectStoreErrorKind::PreconditionFailed,
    );
    assert_eq!(
        map_s3_stream_write_error(&writer.shared, ArtifactS3StreamWriteError::Store(conflict),),
        ArtifactFailureCodeV4::ObjectConflict
    );
    let snapshot = writer.runtime_snapshot();
    assert_eq!(
        snapshot.backend_errors_by_class[&ArtifactRuntimeErrorClass::Timeout],
        1
    );
    assert_eq!(
        snapshot.backend_errors_by_class[&ArtifactRuntimeErrorClass::Conflict],
        1
    );
    assert!(!snapshot.accepting);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_stream_errors_and_compressed_bytes_share_common_writer_health_and_memory_budget() {
    let (_temp, root) = root_fixture();
    let mut writer_config = config();
    writer_config.max_buffered_plaintext_bytes = 1024;
    let writer = ArtifactWriter::start(root, writer_config).await;
    assert!(ArtifactS3MemoryAccount::try_reserve(&*writer.shared, 768));
    assert_eq!(writer.runtime_snapshot().buffered_s3_compressed_bytes, 768);
    assert!(matches!(
        writer.shared.try_reserve_plaintext(257),
        Err(ArtifactFailureCodeV4::ByteCapacityExhausted)
    ));
    let plaintext = writer.shared.try_reserve_plaintext(256).unwrap();
    assert!(!ArtifactS3MemoryAccount::try_reserve(&*writer.shared, 1));
    drop(plaintext);
    ArtifactS3MemoryAccount::release(&*writer.shared, 768);

    assert_eq!(
        map_s3_stream_write_error(
            &writer.shared,
            ArtifactS3StreamWriteError::CapacityExhausted,
        ),
        ArtifactFailureCodeV4::ByteCapacityExhausted
    );
    let conflict = object_store_error(
        ObjectStoreOperation::CompleteMultipart,
        ObjectStoreErrorKind::PreconditionFailed,
    );
    assert_eq!(
        map_s3_stream_write_error(&writer.shared, ArtifactS3StreamWriteError::Store(conflict),),
        ArtifactFailureCodeV4::ObjectConflict
    );
    let abort = object_store_error(
        ObjectStoreOperation::AbortMultipart,
        ObjectStoreErrorKind::Transport,
    );
    assert_eq!(
        map_s3_stream_write_error(
            &writer.shared,
            ArtifactS3StreamWriteError::AbortFailed(abort),
        ),
        ArtifactFailureCodeV4::ObjectFinalizeFailed
    );
    let snapshot = writer.runtime_snapshot();
    assert_eq!(snapshot.buffered_plaintext_bytes, 0);
    assert_eq!(snapshot.buffered_s3_compressed_bytes, 0);
    assert_eq!(
        snapshot.backend_errors_by_class[&ArtifactRuntimeErrorClass::Conflict],
        1
    );
    assert_eq!(
        snapshot.backend_errors_by_class[&ArtifactRuntimeErrorClass::Transport],
        1
    );
    assert!(!snapshot.accepting);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn r98_admitted_s3_compression_retains_bounded_memory_during_drain() {
    let (_temp, root) = root_fixture();
    let mut writer_config = config();
    writer_config.max_buffered_plaintext_bytes = 1024;
    let writer = ArtifactWriter::start(root, writer_config).await;

    writer.shared.begin_draining();
    assert!(!writer.runtime_snapshot().accepting);
    assert!(matches!(
        writer.shared.try_reserve_plaintext(1),
        Err(ArtifactFailureCodeV4::WriterUnavailable)
    ));
    assert!(ArtifactS3MemoryAccount::try_reserve(&*writer.shared, 1024));
    assert!(!ArtifactS3MemoryAccount::try_reserve(&*writer.shared, 1));
    ArtifactS3MemoryAccount::release(&*writer.shared, 1024);
    assert_eq!(writer.runtime_snapshot().buffered_s3_compressed_bytes, 0);

    writer.close_and_drain().await;
}
