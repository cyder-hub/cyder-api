use std::{fs, io::Write, sync::Arc, time::UNIX_EPOCH};

use bytes::Bytes;
use cyder_object_store::{
    ObjectKey, ObjectStore, ObjectStoreErrorKind, ObjectWriteCondition, ObjectWriteSpec,
    ScanRequest, ScanSpace, StagingObjectKey, test_support::InMemoryObjectStore,
};

use super::*;
use {
    crate::service::lifecycle::{
        TASK_CATALOG, TaskFailureCategory, TaskId, TaskReporter, TaskState, TaskSupervisor,
    },
    crate::service::{
        artifact::{
            ArtifactCaptureOutcomeV4, ArtifactCaptureRequestV4, ArtifactContentEncodingV4,
            ArtifactContentTypeV4, ArtifactKindV4, ArtifactPartialReasonV4,
            ArtifactRuntimeLifecycle, ArtifactStreamCaptureRequestV4, ArtifactStreamFinalOutcomeV4,
            local::{
                ArtifactStagingNonceV1, LocalFinalObjectKeyV1, LocalStagingKeyV1, test_object_store,
            },
        },
        request_evidence::EvidenceSubmission,
    },
    cyder_database::{TestDatabase, request_record::models_list_record_fixture},
    cyder_domain::request_evidence::*,
};

fn reconciler_supervision() -> (Arc<TaskSupervisor>, TaskReporter) {
    let supervisor = TaskSupervisor::new();
    let mut reconciler = None;
    for entry in TASK_CATALOG {
        let reporter = supervisor
            .register(
                entry.task_id,
                entry.policy,
                entry.task_id == TaskId::RequestArtifactReconciler,
            )
            .expect("fixed Artifact task should register");
        if entry.task_id == TaskId::RequestArtifactReconciler {
            reconciler = Some(reporter);
        }
    }
    supervisor.seal().expect("fixed test catalog should seal");
    (
        supervisor,
        reconciler.expect("Artifact Reconciler reporter must be registered"),
    )
}

struct ReconcilerFixture {
    _temp: tempfile::TempDir,
    root_path: std::path::PathBuf,
    root: Arc<ObjectStore>,
    database: TestDatabase,
    writer: Arc<ArtifactWriter>,
    reconciler: Arc<ArtifactReconciler>,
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
        worker_concurrency: 2,
        reconcile_interval_seconds: 300,
        reconcile_batch_size: 128,
        orphan_grace_seconds: 3_600,
        ..RequestArtifactConfig::default()
    }
}

async fn fixture(name: &str) -> ReconcilerFixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let temp = tempfile::tempdir().unwrap();
    let root_path = temp.path().join("artifacts");
    let root = test_object_store(&temp, root_path.clone());
    let backend = Arc::new(ArtifactObjectBackend::local(Arc::clone(&root), 0));
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let reconciler = Arc::new(
        ArtifactReconciler::new(database.runtime(), Arc::clone(&writer), backend, &config())
            .unwrap(),
    );
    ReconcilerFixture {
        _temp: temp,
        root_path,
        root,
        database,
        writer,
        reconciler,
    }
}

async fn capture(
    fixture: &ReconcilerFixture,
    request_id: &str,
) -> super::super::ArtifactInitialManifestV4 {
    fixture
        .writer
        .capture(
            ArtifactCaptureRequestV4::try_new(
                request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                Bytes::from_static(b"artifact reconcile body"),
                1_700_000_000_030,
            )
            .unwrap(),
        )
        .resolve()
        .await
        .unwrap()
}

async fn persist(
    fixture: &ReconcilerFixture,
    request_id_value: &str,
    manifest: super::super::ArtifactInitialManifestV4,
) {
    let record = models_list_record_fixture(request_id_value, 1_700_000_000_000);
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: record,
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: vec![manifest],
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(fixture.database.runtime().as_ref(), &envelope)
        .await
        .unwrap();
}

fn object_path(
    fixture: &ReconcilerFixture,
    manifest: &super::super::ArtifactInitialManifestV4,
) -> std::path::PathBuf {
    fixture
        .root_path
        .join(manifest.object_key().unwrap().as_str())
}

async fn persisted(
    fixture: &ReconcilerFixture,
    request_id: &str,
) -> cyder_database::request_artifact::PersistedRequestArtifactV4 {
    RequestRecordRepository::get_artifact_by_request_and_kind(
        fixture.database.runtime().as_ref(),
        &RequestRecordId::parse(request_id).unwrap(),
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap()
}

#[test]
fn reconciler_typed_tick_failure_recovers_without_losing_failure_history() {
    let (supervisor, reporter) = reconciler_supervision();
    assert!(reporter.entered_run_body());

    report_reconcile_task_tick(
        Some(&reporter),
        ArtifactReconcileTick {
            errors: 1,
            ..ArtifactReconcileTick::default()
        },
    );
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()].state,
        TaskState::Degraded
    );
    report_reconcile_task_tick(Some(&reporter), ArtifactReconcileTick::default());

    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()];
    assert_eq!(task.state, TaskState::Running);
    assert!(task.last_failure_at.is_some());
    assert_eq!(task.failure_counts.get(TaskFailureCategory::TickFailed), 1);
}

#[tokio::test]
async fn reconciler_panic_marks_writer_observation_degraded_and_is_not_critical() {
    let _temp = tempfile::tempdir().unwrap();
    let root = test_object_store(&_temp, _temp.path().join("artifacts"));
    let backend = Arc::new(ArtifactObjectBackend::local(root, 0));
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let (supervisor, reporter) = reconciler_supervision();

    supervise_reconciler_worker(
        async {
            panic!("Artifact reconciler panic payload must remain private");
        },
        Arc::clone(&writer),
        Some(reporter),
    )
    .await;

    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Degraded
    );
    assert!(supervisor.subscribe_critical_fault().borrow().is_none());
    writer.close_and_drain().await;
}

#[tokio::test]
async fn reconciler_panic_during_stop_remains_degraded() {
    let _temp = tempfile::tempdir().unwrap();
    let root = test_object_store(&_temp, _temp.path().join("artifacts"));
    let backend = Arc::new(ArtifactObjectBackend::local(root, 0));
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let (supervisor, reporter) = reconciler_supervision();
    assert!(reporter.entered_run_body());
    assert!(supervisor.request_stop());

    supervise_reconciler_worker(
        async {
            panic!("Artifact reconciler shutdown panic canary");
        },
        Arc::clone(&writer),
        Some(reporter),
    )
    .await;

    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::Panic));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::Panic), 1);
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Degraded
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn reconciler_owner_reports_stopped_only_after_join_and_preserves_deadline_path() {
    let database =
        TestDatabase::new_sqlite_default("artifact-reconcile-supervised-stop.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let temp = tempfile::tempdir().unwrap();
    let root = test_object_store(&temp, temp.path().join("artifacts"));
    let backend = Arc::new(ArtifactObjectBackend::local(root, 0));
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let (supervisor, reporter) = reconciler_supervision();
    let reconciler = Arc::new(
        ArtifactReconciler::new_with_task_reporter(
            database.runtime(),
            Arc::clone(&writer),
            backend,
            &config(),
            reporter,
        )
        .expect("supervised reconciler should construct"),
    );
    reconciler.start();
    supervisor
        .wait_for_startup()
        .await
        .expect("reconciler run body should satisfy startup");

    assert!(supervisor.request_stop());
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()].state,
        TaskState::Stopping
    );
    reconciler.shutdown().await;

    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()];
    assert_eq!(task.state, TaskState::Stopped);
    for category in TaskFailureCategory::ALL {
        assert_eq!(task.failure_counts.get(category), 0);
    }
    writer.close_and_drain().await;
}

#[tokio::test]
async fn reconciler_aborted_join_is_terminal_degraded_without_restart() {
    let database =
        TestDatabase::new_sqlite_default("artifact-reconcile-supervised-join.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let temp = tempfile::tempdir().unwrap();
    let root = test_object_store(&temp, temp.path().join("artifacts"));
    let backend = Arc::new(ArtifactObjectBackend::local(root, 0));
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let (supervisor, reporter) = reconciler_supervision();
    let reconciler = Arc::new(
        ArtifactReconciler::new_with_task_reporter(
            database.runtime(),
            Arc::clone(&writer),
            backend,
            &config(),
            reporter,
        )
        .expect("supervised reconciler should construct"),
    );
    reconciler.start();
    supervisor
        .wait_for_startup()
        .await
        .expect("reconciler run body should satisfy startup");
    reconciler.abort_worker_for_test().await;

    reconciler.shutdown().await;

    let task = supervisor.snapshot().tasks[TaskId::RequestArtifactReconciler.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert_eq!(task.failure_category, Some(TaskFailureCategory::JoinFailed));
    assert_eq!(task.failure_counts.get(TaskFailureCategory::JoinFailed), 1);
    assert_eq!(
        writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Degraded
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn staging_grace_is_strict_and_unknown_content_is_preserved_and_degraded() {
    let fixture = fixture("artifact-reconcile-staging.sqlite").await;
    let staging_key = LocalStagingKeyV1::for_request(
        RequestRecordId::parse("1f1cc9e5-12f7-45eb-a020-71a0b742fef1").unwrap(),
        ArtifactKindV4::DownstreamRequest,
        ArtifactStagingNonceV1::from_bytes([0x22; 16]),
    );
    let final_key = LocalFinalObjectKeyV1::for_request(
        staging_key.request_id().clone(),
        staging_key.artifact_kind(),
    );
    let write_spec = ObjectWriteSpec::new(
        ObjectKey::parse(final_key.object_key().as_str()).unwrap(),
        ObjectWriteCondition::IfAbsent,
    )
    .with_staging_key(StagingObjectKey::parse(staging_key.relative_key()).unwrap());
    let mut file = fixture.root.begin_write_blocking(write_spec).unwrap();
    file.write_all(b"stale").unwrap();
    drop(file);
    let path = fixture.root_path.join(staging_key.relative_key());
    let modified_at = i64::try_from(
        fs::metadata(&path)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let unknown = fixture.root_path.join("staging/v1/operator-note");
    fs::write(&unknown, b"preserve").unwrap();

    let boundary = fixture.reconciler.tick(modified_at + 3_600_000).await;
    assert!(path.exists(), "exact grace boundary is not stale");
    assert!(unknown.exists());
    assert!(boundary.errors >= 1);

    let expired = fixture.reconciler.tick(modified_at + 3_600_001).await;
    assert!(!path.exists());
    assert!(unknown.exists());
    assert_eq!(expired.deleted, 1);
    let snapshot = fixture.writer.runtime_snapshot();
    assert_eq!(snapshot.reconcile_passes, 2);
    assert!(snapshot.reconcile_errors >= 2);
    assert_eq!(
        snapshot.lifecycle,
        super::super::ArtifactRuntimeLifecycle::Degraded
    );
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn active_stream_ownership_prevents_stale_staging_reconciliation() {
    let fixture = fixture("artifact-reconcile-active-stream.sqlite").await;
    let request_id = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
    let (session, handle) = fixture
        .writer
        .start_stream(
            ArtifactStreamCaptureRequestV4::try_new(
                request_id,
                ArtifactKindV4::UpstreamResponse,
                ArtifactContentTypeV4::Text,
                ArtifactContentEncodingV4::Identity,
                1_700_000_000_030,
            )
            .unwrap(),
        )
        .into_parts();
    let staging_parent = fixture.root_path.join("staging/v1").join(request_id);
    let staging_path = loop {
        if let Ok(mut entries) = fs::read_dir(&staging_parent)
            && let Some(Ok(entry)) = entries.next()
        {
            break entry.path();
        }
        tokio::task::yield_now().await;
    };
    let modified_at = i64::try_from(
        fs::metadata(&staging_path)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    assert!(fixture.writer.owns_artifact(
        &RequestRecordId::parse(request_id).unwrap(),
        ArtifactKindV4::UpstreamResponse,
    ));

    let tick = fixture.reconciler.tick(modified_at + 3_600_001).await;
    assert_eq!(tick.deleted, 0);
    assert!(staging_path.is_file());

    session.abort();
    let _ = handle.resolve().await.unwrap();
    assert!(!staging_path.exists());
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn finalized_orphan_is_deleted_only_after_database_confirms_absence() {
    let fixture = fixture("artifact-reconcile-final.sqlite").await;
    let orphan_id = "2f1cc9e5-12f7-45eb-a020-71a0b742fef2";
    let retained_id = "3f1cc9e5-12f7-45eb-a020-71a0b742fef3";
    let partial_id = "4f1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let orphan = capture(&fixture, orphan_id).await;
    let retained = capture(&fixture, retained_id).await;
    persist(&fixture, retained_id, retained.clone()).await;
    let (partial_session, partial_handle) = fixture
        .writer
        .start_stream(
            ArtifactStreamCaptureRequestV4::try_new(
                partial_id,
                ArtifactKindV4::UpstreamResponse,
                ArtifactContentTypeV4::Text,
                ArtifactContentEncodingV4::Identity,
                1_700_000_000_030,
            )
            .unwrap(),
        )
        .into_parts();
    partial_session.finish(ArtifactStreamFinalOutcomeV4::Partial(
        ArtifactPartialReasonV4::ExecutionInterrupted,
    ));
    let partial = partial_handle.resolve().await.unwrap();
    assert_eq!(partial.capture_outcome(), ArtifactCaptureOutcomeV4::Partial);
    persist(&fixture, partial_id, partial.clone()).await;
    let orphan_path = object_path(&fixture, &orphan);
    let retained_path = object_path(&fixture, &retained);
    let partial_path = object_path(&fixture, &partial);

    let tick = fixture.reconciler.tick(i64::MAX / 2).await;
    assert!(!orphan_path.exists());
    assert!(retained_path.exists());
    assert!(partial_path.exists());
    assert_eq!(tick.deleted, 1);
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn finalized_object_is_preserved_while_evidence_persistence_owns_it() {
    let fixture = fixture("artifact-reconcile-finalizing.sqlite").await;
    let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
    let request_id = RequestRecordId::parse(request_id).unwrap();
    let mut manifests = Vec::new();
    let mut ownership = Vec::new();
    for (index, kind) in ArtifactKindV4::ALL.into_iter().enumerate() {
        let resolved = fixture
            .writer
            .capture(
                ArtifactCaptureRequestV4::try_new(
                    request_id.as_str(),
                    kind,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    Bytes::from(format!("finalized stage {index} but not persisted")),
                    1_700_000_000_030 + index as i64,
                )
                .unwrap(),
            )
            .resolve_for_finalization(&CancellationToken::new())
            .await;
        let (manifest, guard) = resolved.into_parts();
        manifests.push(manifest);
        ownership.extend(guard);
    }
    let paths = manifests
        .iter()
        .map(|manifest| object_path(&fixture, manifest))
        .collect::<Vec<_>>();
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: models_list_record_fixture(request_id.as_str(), 1_700_000_000_000),
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: manifests,
    })
    .unwrap();
    let submission = EvidenceSubmission::with_resources(
        SubmissionSequence::new(1).unwrap(),
        envelope,
        ownership,
        None,
    );

    let protected = fixture.reconciler.tick(i64::MAX / 2).await;
    assert!(paths.iter().all(|path| path.exists()));
    assert!(
        ArtifactKindV4::ALL
            .into_iter()
            .all(|kind| fixture.writer.owns_artifact(&request_id, kind))
    );
    assert_eq!(protected.deleted, 0);

    drop(submission);
    let orphaned = fixture.reconciler.tick(i64::MAX / 2).await;
    assert!(paths.iter().all(|path| !path.exists()));
    assert!(
        ArtifactKindV4::ALL
            .into_iter()
            .all(|kind| !fixture.writer.owns_artifact(&request_id, kind))
    );
    assert_eq!(orphaned.deleted, 4);
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn database_unavailable_never_deletes_finalized_object_bytes() {
    let fixture = fixture("artifact-reconcile-db-unavailable.sqlite").await;
    let manifest = capture(&fixture, "4f1cc9e5-12f7-45eb-a020-71a0b742fef4").await;
    let path = object_path(&fixture, &manifest);
    let before = fs::read(&path).unwrap();
    fixture.database.runtime().close_and_drain().await;

    let tick = fixture.reconciler.tick(i64::MAX / 2).await;
    assert!(tick.errors >= 1);
    assert_eq!(fs::read(&path).unwrap(), before);
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn present_rows_transition_missing_or_corrupt_without_changing_initial_manifest() {
    let missing_fixture = fixture("artifact-reconcile-missing.sqlite").await;
    let missing_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
    let missing_manifest = capture(&missing_fixture, missing_id).await;
    persist(&missing_fixture, missing_id, missing_manifest.clone()).await;
    fs::remove_file(object_path(&missing_fixture, &missing_manifest)).unwrap();
    let missing_tick = missing_fixture.reconciler.tick(i64::MAX / 2).await;
    let missing = persisted(&missing_fixture, missing_id).await;
    assert_eq!(missing_tick.missing, 1);
    assert_eq!(missing.object_state, ArtifactObjectStateV4::Missing);
    assert_eq!(missing.initial_manifest, missing_manifest);
    missing_fixture.writer.close_and_drain().await;

    let corrupt_fixture = fixture("artifact-reconcile-corrupt.sqlite").await;
    let corrupt_id = "7f1cc9e5-12f7-45eb-a020-71a0b742fef7";
    let corrupt_manifest = capture(&corrupt_fixture, corrupt_id).await;
    persist(&corrupt_fixture, corrupt_id, corrupt_manifest.clone()).await;
    let corrupt_path = object_path(&corrupt_fixture, &corrupt_manifest);
    let mut bytes = fs::read(&corrupt_path).unwrap();
    bytes.push(0);
    fs::write(corrupt_path, bytes).unwrap();
    let corrupt_tick = corrupt_fixture.reconciler.tick(i64::MAX / 2).await;
    let corrupt = persisted(&corrupt_fixture, corrupt_id).await;
    assert_eq!(corrupt_tick.corrupt, 1);
    assert_eq!(corrupt.object_state, ArtifactObjectStateV4::Corrupt);
    assert_eq!(corrupt.initial_manifest, corrupt_manifest);
    corrupt_fixture.writer.close_and_drain().await;
}

#[tokio::test(start_paused = true)]
async fn supervisor_runs_on_startup_and_each_five_minute_boundary() {
    let fixture = fixture("artifact-reconcile-schedule.sqlite").await;
    fixture.reconciler.start();
    fixture.reconciler.wait_for_passes(1).await;
    assert_eq!(fixture.writer.runtime_snapshot().reconcile_passes, 1);

    tokio::time::advance(Duration::from_secs(299)).await;
    tokio::task::yield_now().await;
    assert_eq!(fixture.writer.runtime_snapshot().reconcile_passes, 1);
    tokio::time::advance(Duration::from_secs(1)).await;
    fixture.reconciler.wait_for_passes(2).await;
    assert_eq!(fixture.writer.runtime_snapshot().reconcile_passes, 2);

    fixture.reconciler.shutdown().await;
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_generic_scan_reconciles_probe_multipart_final_orphan_and_preserves_db_reference() {
    let database = TestDatabase::new_sqlite_default("artifact-reconcile-s3-generic.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let memory = Arc::new(InMemoryObjectStore::default());
    memory
        .startup(&super::super::artifact_namespace_marker().unwrap())
        .await
        .unwrap();
    let backend = Arc::new(ArtifactObjectBackend::in_memory_s3(
        Arc::clone(&memory),
        Duration::from_secs(30),
        0,
    ));
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let reconciler = ArtifactReconciler::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
        &config(),
    )
    .unwrap();

    let capture = |request_id: &'static str| {
        let writer = Arc::clone(&writer);
        async move {
            writer
                .capture(
                    ArtifactCaptureRequestV4::try_new(
                        request_id,
                        ArtifactKindV4::DownstreamRequest,
                        ArtifactContentTypeV4::Json,
                        ArtifactContentEncodingV4::Identity,
                        Bytes::from_static(b"generic S3 reconcile bytes"),
                        1_700_000_000_030,
                    )
                    .unwrap(),
                )
                .resolve()
                .await
                .unwrap()
        }
    };
    let orphan_id = "1f1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let retained_id = "2f1cc9e5-12f7-45eb-a020-71a0b742fef2";
    let orphan = capture(orphan_id).await;
    let retained = capture(retained_id).await;
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: models_list_record_fixture(retained_id, 1_700_000_000_000),
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: vec![retained.clone()],
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
        .await
        .unwrap();

    let probe_key =
        ObjectKey::parse("staging/v1/probes/3f1cc9e5-12f7-45eb-a020-71a0b742fef3").unwrap();
    let mut probe = memory
        .begin_write_blocking(ObjectWriteSpec::new(
            probe_key.clone(),
            ObjectWriteCondition::Unconditional,
        ))
        .unwrap();
    probe.write_all(b"stale probe").unwrap();
    memory.finish_write_blocking(probe).unwrap();

    let upload_request = RequestRecordId::parse("4f1cc9e5-12f7-45eb-a020-71a0b742fef4").unwrap();
    let upload_spec = super::super::ArtifactObjectStoreSpec::try_for_request(
        &upload_request,
        ArtifactKindV4::UpstreamResponse,
    )
    .unwrap();
    memory
        .create_multipart_blocking(upload_spec.write_spec().clone())
        .unwrap();

    let tick = reconciler.tick(i64::MAX / 2).await;
    assert_eq!(tick.deleted, 3);
    for key in [
        ObjectKey::parse(orphan.object_key().unwrap().as_str()).unwrap(),
        probe_key,
    ] {
        assert_eq!(
            memory.head_blocking(&key).unwrap_err().kind(),
            ObjectStoreErrorKind::NotFound
        );
    }
    memory
        .head_blocking(&ObjectKey::parse(retained.object_key().unwrap().as_str()).unwrap())
        .unwrap();
    assert!(
        memory
            .scan_blocking(ScanRequest::try_new(ScanSpace::Multipart, None, None, 16).unwrap(),)
            .unwrap()
            .entries
            .is_empty()
    );
    writer.close_and_drain().await;
}
