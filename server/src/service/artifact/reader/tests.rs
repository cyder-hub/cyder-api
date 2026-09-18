use std::{
    fs,
    io::{Read, Write},
    sync::Arc,
};

use cyder_object_store::{
    ObjectCapacity, ObjectKey, ObjectStore, ObjectStoreErrorKind, ObjectStoreOperation,
    ObjectWriteCondition, ObjectWriteSpec,
    test_support::{FaultScript, InMemoryObjectStore, ScriptedFault},
};

use super::*;
use {
    crate::config::RequestArtifactConfig,
    crate::service::artifact::{
        ArtifactCaptureRequestV4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
        ArtifactInitialManifestV4, ArtifactReconciler, ArtifactStreamCaptureRequestV4,
        ArtifactStreamFinalOutcomeV4, artifact_namespace_marker,
        local::{LocalFinalObjectKeyV1, test_object_store},
    },
    cyder_database::{TestDatabase, request_record::models_list_record_fixture},
    cyder_domain::request_evidence::*,
};

struct ReaderFixture {
    _temp: tempfile::TempDir,
    root_path: std::path::PathBuf,
    root: Arc<ObjectStore>,
    database: TestDatabase,
    writer: Arc<ArtifactWriter>,
    reader: ArtifactReader,
    request_id: RequestRecordId,
    body: Bytes,
    manifest: ArtifactInitialManifestV4,
}

async fn fixture(name: &str, request_id_value: &str, body: Bytes) -> ReaderFixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let temp = tempfile::tempdir().unwrap();
    let root_path = temp.path().join("artifacts");
    let root = test_object_store(&temp, root_path.clone());
    let backend = Arc::new(ArtifactObjectBackend::local(Arc::clone(&root), 0));
    let writer = Arc::new(
        ArtifactWriter::start(
            Arc::clone(&backend),
            RequestArtifactConfig {
                backend: crate::config::RequestArtifactBackendConfig::Local(
                    crate::config::RequestArtifactLocalBackendConfig {
                        min_free_bytes: 1,
                        min_free_percent: 1,
                        ..Default::default()
                    },
                ),
                worker_concurrency: 2,
                ..RequestArtifactConfig::default()
            },
        )
        .await,
    );
    let request_id = RequestRecordId::parse(request_id_value).unwrap();
    let manifest = writer
        .capture(
            ArtifactCaptureRequestV4::try_new(
                request_id_value,
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                body.clone(),
                1_700_000_000_030,
            )
            .unwrap(),
        )
        .resolve()
        .await
        .unwrap();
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
        artifact_initial_manifests: vec![manifest.clone()],
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
        .await
        .unwrap();
    let reader = ArtifactReader::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
    );
    ReaderFixture {
        _temp: temp,
        root_path,
        root,
        database,
        writer,
        reader,
        request_id,
        body,
        manifest,
    }
}

async fn collect_stream(
    mut stream: ArtifactReadStream,
) -> (Vec<u8>, Option<ArtifactReadStreamError>) {
    let mut bytes = Vec::new();
    let mut error = None;
    while let Some(chunk) = stream.next_chunk().await {
        match chunk {
            Ok(chunk) => bytes.extend_from_slice(&chunk),
            Err(actual) => {
                error = Some(actual);
                break;
            }
        }
    }
    stream.wait_finished().await;
    (bytes, error)
}

fn final_key(fixture: &ReaderFixture) -> LocalFinalObjectKeyV1 {
    LocalFinalObjectKeyV1::parse_for_request(
        fixture.request_id.clone(),
        ArtifactKindV4::DownstreamRequest,
        fixture.manifest.object_key().unwrap().as_str(),
    )
    .unwrap()
}

async fn persisted(
    fixture: &ReaderFixture,
) -> cyder_database::request_artifact::PersistedRequestArtifactV4 {
    RequestRecordRepository::get_artifact_by_request_and_kind(
        fixture.database.runtime().as_ref(),
        &fixture.request_id,
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap()
}

struct S3ReaderFixture {
    database: TestDatabase,
    writer: Arc<ArtifactWriter>,
    reader: ArtifactReader,
    memory: Arc<InMemoryObjectStore>,
    request_id: RequestRecordId,
    body: Bytes,
    manifest: ArtifactInitialManifestV4,
    faults: FaultScript,
}

async fn s3_fixture(name: &str, request_id_value: &str, body: Bytes) -> S3ReaderFixture {
    s3_fixture_with_faults(name, request_id_value, body, FaultScript::default()).await
}

async fn s3_fixture_with_faults(
    name: &str,
    request_id_value: &str,
    body: Bytes,
    faults: FaultScript,
) -> S3ReaderFixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let memory = Arc::new(InMemoryObjectStore::new(faults.clone()));
    memory
        .startup(&artifact_namespace_marker().unwrap())
        .await
        .unwrap();
    let backend = Arc::new(ArtifactObjectBackend::in_memory_s3(
        Arc::clone(&memory),
        std::time::Duration::from_secs(30),
        0,
    ));
    let writer = Arc::new(
        ArtifactWriter::start(
            Arc::clone(&backend),
            RequestArtifactConfig {
                worker_concurrency: 2,
                ..RequestArtifactConfig::default()
            },
        )
        .await,
    );
    let request_id = RequestRecordId::parse(request_id_value).unwrap();
    let manifest = writer
        .capture(
            ArtifactCaptureRequestV4::try_new(
                request_id_value,
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                body.clone(),
                1_700_000_000_030,
            )
            .unwrap(),
        )
        .resolve()
        .await
        .unwrap();
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: models_list_record_fixture(request_id_value, 1_700_000_000_000),
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: vec![manifest.clone()],
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
        .await
        .unwrap();
    let reader = ArtifactReader::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
    );
    S3ReaderFixture {
        database,
        writer,
        reader,
        memory,
        request_id,
        body,
        manifest,
        faults,
    }
}

async fn s3_open(
    fixture: &S3ReaderFixture,
    encoding: ArtifactReadEncoding,
) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
    fixture
        .reader
        .open(
            fixture.request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            encoding,
        )
        .await
}

async fn s3_persisted(fixture: &S3ReaderFixture) -> PersistedRequestArtifactV4 {
    RequestRecordRepository::get_artifact_by_request_and_kind(
        fixture.database.runtime().as_ref(),
        &fixture.request_id,
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap()
}

fn s3_stored(fixture: &S3ReaderFixture) -> Bytes {
    let key = ObjectKey::parse(fixture.manifest.object_key().unwrap().as_str()).unwrap();
    let mut reader = fixture.memory.open_reader_blocking(&key).unwrap();
    let mut stored = Vec::new();
    reader.read_to_end(&mut stored).unwrap();
    Bytes::from(stored)
}

fn replace_s3_stored(fixture: &S3ReaderFixture, bytes: Bytes) {
    let key = ObjectKey::parse(fixture.manifest.object_key().unwrap().as_str()).unwrap();
    let mut writer = fixture
        .memory
        .begin_write_blocking(ObjectWriteSpec::new(
            key,
            ObjectWriteCondition::Unconditional,
        ))
        .unwrap();
    writer.write_all(&bytes).unwrap();
    fixture.memory.finish_write_blocking(writer).unwrap();
}

#[tokio::test]
async fn gzip_and_identity_reads_stream_verified_exact_bytes_and_update_last_verified() {
    let fixture = fixture(
        "artifact-reader-success.sqlite",
        "9f1cc9e5-12f7-45eb-a020-71a0b742fef9",
        Bytes::from(
            (0_u32..100_000)
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    )
    .await;
    let gzip = fixture
        .reader
        .open(
            fixture.request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Gzip,
        )
        .await
        .unwrap();
    assert_eq!(
        gzip.content_length,
        fixture.manifest.stored_size_bytes().unwrap() as u64
    );
    let (gzip_bytes, error) = collect_stream(gzip).await;
    assert_eq!(error, None);
    assert_eq!(
        lower_digest(Sha256::digest(&gzip_bytes)),
        fixture.manifest.object_sha256().unwrap()
    );

    let identity = fixture
        .reader
        .open(
            fixture.request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    assert_eq!(identity.content_length, fixture.body.len() as u64);
    let (identity_bytes, error) = collect_stream(identity).await;
    assert_eq!(error, None);
    assert_eq!(identity_bytes, fixture.body);
    let persisted = persisted(&fixture).await;
    assert_eq!(persisted.object_state, ArtifactObjectStateV4::Present);
    assert!(persisted.last_verified_at.is_some());
    assert_eq!(persisted.initial_manifest, fixture.manifest);
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn all_four_kinds_share_safe_open_missing_and_corrupt_lifecycle_contracts() {
    let database = TestDatabase::new_sqlite_default("artifact-reader-four-kinds.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let temp = tempfile::tempdir().unwrap();
    let root_path = temp.path().join("artifacts");
    let root = test_object_store(&temp, root_path.clone());
    let backend = Arc::new(ArtifactObjectBackend::local(Arc::clone(&root), 0));
    let writer = Arc::new(
        ArtifactWriter::start(
            Arc::clone(&backend),
            RequestArtifactConfig {
                backend: crate::config::RequestArtifactBackendConfig::Local(
                    crate::config::RequestArtifactLocalBackendConfig {
                        min_free_bytes: 1,
                        min_free_percent: 1,
                        ..Default::default()
                    },
                ),
                worker_concurrency: 2,
                ..RequestArtifactConfig::default()
            },
        )
        .await,
    );
    let request_id_value = "ef1cc9e5-12f7-45eb-a020-71a0b742fefe";
    let request_id = RequestRecordId::parse(request_id_value).unwrap();
    let mut bodies = Vec::new();
    let mut manifests = Vec::new();
    for (index, kind) in ArtifactKindV4::ALL.into_iter().enumerate() {
        let body = Bytes::from(format!("finite-stage-{index}"));
        let manifest = writer
            .capture(
                ArtifactCaptureRequestV4::try_new(
                    request_id_value,
                    kind,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    body.clone(),
                    1_700_000_000_030 + index as i64,
                )
                .unwrap(),
            )
            .resolve()
            .await
            .unwrap();
        bodies.push(body);
        manifests.push(manifest);
    }
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: models_list_record_fixture(request_id_value, 1_700_000_000_000),
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: manifests.clone(),
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
        .await
        .unwrap();
    let reader = ArtifactReader::new(database.runtime(), Arc::clone(&writer), backend);

    for ((kind, body), manifest) in ArtifactKindV4::ALL.into_iter().zip(&bodies).zip(&manifests) {
        let stream = reader
            .open(request_id.clone(), kind, ArtifactReadEncoding::Identity)
            .await
            .expect("all four kinds should pass the same safe-open checks");
        let (read, error) = collect_stream(stream).await;
        assert_eq!(error, None);
        assert_eq!(&read, body.as_ref());
        assert!(
            root_path
                .join(manifest.object_key().unwrap().as_str())
                .is_file()
        );
    }

    let missing_kind = ArtifactKindV4::UpstreamRequest;
    let missing_key = ObjectKey::parse(manifests[1].object_key().unwrap().as_str()).unwrap();
    root.delete_blocking(&missing_key).unwrap();
    assert_eq!(
        reader
            .open(
                request_id.clone(),
                missing_kind,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Missing
    );

    let corrupt_kind = ArtifactKindV4::UpstreamResponse;
    let corrupt_path = root_path.join(manifests[2].object_key().unwrap().as_str());
    let mut corrupt = fs::read(&corrupt_path).unwrap();
    corrupt.push(0);
    fs::write(corrupt_path, corrupt).unwrap();
    assert_eq!(
        reader
            .open(
                request_id.clone(),
                corrupt_kind,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Corrupt
    );
    assert_eq!(
        RequestRecordRepository::get_artifact_by_request_and_kind(
            database.runtime().as_ref(),
            &request_id,
            missing_kind,
        )
        .await
        .unwrap()
        .unwrap()
        .object_state,
        ArtifactObjectStateV4::Missing
    );
    assert_eq!(
        RequestRecordRepository::get_artifact_by_request_and_kind(
            database.runtime().as_ref(),
            &request_id,
            corrupt_kind,
        )
        .await
        .unwrap()
        .unwrap()
        .object_state,
        ArtifactObjectStateV4::Corrupt
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn missing_object_transitions_missing_and_exact_recreation_recovers_present() {
    let fixture = fixture(
        "artifact-reader-missing.sqlite",
        "af1cc9e5-12f7-45eb-a020-71a0b742fefa",
        Bytes::from_static(b"recover me"),
    )
    .await;
    fixture
        .root
        .delete_blocking(&ObjectKey::parse(final_key(&fixture).object_key().as_str()).unwrap())
        .unwrap();
    assert_eq!(
        fixture
            .reader
            .open(
                fixture.request_id.clone(),
                ArtifactKindV4::DownstreamRequest,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Missing
    );
    assert_eq!(
        persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Missing
    );

    let recreated = fixture
        .writer
        .capture(
            ArtifactCaptureRequestV4::try_new(
                fixture.request_id.as_str(),
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                fixture.body.clone(),
                1_700_000_000_040,
            )
            .unwrap(),
        )
        .resolve()
        .await
        .unwrap();
    assert_eq!(recreated.object_sha256(), fixture.manifest.object_sha256());
    let stream = fixture
        .reader
        .open(
            fixture.request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    let (bytes, error) = collect_stream(stream).await;
    assert_eq!(error, None);
    assert_eq!(bytes, fixture.body);
    let recovered = persisted(&fixture).await;
    assert_eq!(recovered.object_state, ArtifactObjectStateV4::Present);
    assert_eq!(recovered.initial_manifest, fixture.manifest);
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn in_memory_test_support_covers_artifact_finite_stream_reader_integrity_evidence_and_reconcile()
 {
    let database = TestDatabase::new_sqlite_default("artifact-in-memory-integration.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let memory = Arc::new(
        InMemoryObjectStore::default().with_capacity(ObjectCapacity {
            total_bytes: 1 << 30,
            available_bytes: 1 << 29,
        }),
    );
    memory
        .startup(&artifact_namespace_marker().unwrap())
        .await
        .unwrap();
    let backend = Arc::new(ArtifactObjectBackend::in_memory_local(
        Arc::clone(&memory),
        0,
    ));
    let config = RequestArtifactConfig {
        backend: crate::config::RequestArtifactBackendConfig::Local(
            crate::config::RequestArtifactLocalBackendConfig {
                min_free_bytes: 1,
                min_free_percent: 1,
                ..Default::default()
            },
        ),
        worker_concurrency: 2,
        reconcile_batch_size: 128,
        orphan_grace_seconds: 1,
        ..RequestArtifactConfig::default()
    };
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config.clone()).await);
    let request_id_value = "0f1cc9e5-12f7-45eb-a020-71a0b742fef0";
    let request_id = RequestRecordId::parse(request_id_value).unwrap();
    let finite_body = Bytes::from_static(b"in-memory finite artifact");
    let finite_request = || {
        ArtifactCaptureRequestV4::try_new(
            request_id_value,
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Identity,
            finite_body.clone(),
            1_700_000_000_030,
        )
        .unwrap()
    };
    let finite = writer.capture(finite_request()).resolve().await.unwrap();
    let reused = writer.capture(finite_request()).resolve().await.unwrap();
    assert_eq!(reused.object_sha256(), finite.object_sha256());
    assert_eq!(reused.stored_size_bytes(), finite.stored_size_bytes());

    let stream_body = Bytes::from_static(b"stream-a|stream-b");
    let (mut stream, stream_handle) = writer
        .start_stream(
            ArtifactStreamCaptureRequestV4::try_new(
                request_id_value,
                ArtifactKindV4::UpstreamResponse,
                ArtifactContentTypeV4::Text,
                ArtifactContentEncodingV4::Identity,
                1_700_000_000_031,
            )
            .unwrap(),
        )
        .into_parts();
    stream.try_append(stream_body.slice(..9)).unwrap();
    stream.try_append(stream_body.slice(9..)).unwrap();
    stream.finish(ArtifactStreamFinalOutcomeV4::Complete);
    let streamed = stream_handle.resolve().await.unwrap();

    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: models_list_record_fixture(request_id_value, 1_700_000_000_000),
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: vec![finite.clone(), streamed.clone()],
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
        .await
        .unwrap();
    let reader = ArtifactReader::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
    );

    for (kind, expected) in [
        (ArtifactKindV4::DownstreamRequest, finite_body.as_ref()),
        (ArtifactKindV4::UpstreamResponse, stream_body.as_ref()),
    ] {
        let opened = reader
            .open(request_id.clone(), kind, ArtifactReadEncoding::Identity)
            .await
            .unwrap();
        let (bytes, error) = collect_stream(opened).await;
        assert_eq!(error, None);
        assert_eq!(bytes, expected);
    }

    let finite_key = ObjectKey::parse(finite.object_key().unwrap().as_str()).unwrap();
    memory.delete_blocking(&finite_key).unwrap();
    assert_eq!(
        reader
            .open(
                request_id.clone(),
                ArtifactKindV4::DownstreamRequest,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Missing
    );
    let restored = writer.capture(finite_request()).resolve().await.unwrap();
    assert_eq!(restored.object_sha256(), finite.object_sha256());
    let restored = reader
        .open(
            request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    let (restored, error) = collect_stream(restored).await;
    assert_eq!(error, None);
    assert_eq!(restored, finite_body);

    let streamed_key = ObjectKey::parse(streamed.object_key().unwrap().as_str()).unwrap();
    let corrupt_size = usize::try_from(streamed.stored_size_bytes().unwrap()).unwrap() + 1;
    let mut corrupt = memory
        .begin_write_blocking(ObjectWriteSpec::new(
            streamed_key,
            ObjectWriteCondition::Unconditional,
        ))
        .unwrap();
    corrupt.write_all(&vec![0x55; corrupt_size]).unwrap();
    memory.finish_write_blocking(corrupt).unwrap();
    assert_eq!(
        reader
            .open(
                request_id.clone(),
                ArtifactKindV4::UpstreamResponse,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Corrupt
    );

    let orphan_id = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
    let orphan = writer
        .capture(
            ArtifactCaptureRequestV4::try_new(
                orphan_id,
                ArtifactKindV4::DownstreamResponse,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                Bytes::from_static(b"unpersisted orphan"),
                1_700_000_000_032,
            )
            .unwrap(),
        )
        .resolve()
        .await
        .unwrap();
    let orphan_key = ObjectKey::parse(orphan.object_key().unwrap().as_str()).unwrap();
    let reconciler = ArtifactReconciler::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
        &config,
    )
    .unwrap();
    let tick = reconciler.tick(i64::MAX / 2).await;
    assert_eq!(tick.deleted, 1);
    assert_eq!(
        memory.head_blocking(&orphan_key).unwrap_err().kind(),
        ObjectStoreErrorKind::NotFound
    );
    assert_eq!(
        RequestRecordRepository::get_artifact_by_request_and_kind(
            database.runtime().as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap()
        .object_state,
        ArtifactObjectStateV4::Present
    );
    assert_eq!(
        RequestRecordRepository::get_artifact_by_request_and_kind(
            database.runtime().as_ref(),
            &request_id,
            ArtifactKindV4::UpstreamResponse,
        )
        .await
        .unwrap()
        .unwrap()
        .object_state,
        ArtifactObjectStateV4::Corrupt
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn same_size_hash_corruption_withholds_tail_marks_corrupt_and_next_open_fails_early() {
    let fixture = fixture(
        "artifact-reader-corrupt.sqlite",
        "bf1cc9e5-12f7-45eb-a020-71a0b742fefb",
        Bytes::from(
            (0_u32..200_000)
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    )
    .await;
    let object_path = fixture
        .root_path
        .join(fixture.manifest.object_key().unwrap().as_str());
    let mut object = fs::read(&object_path).unwrap();
    let midpoint = object.len() / 2;
    object[midpoint] ^= 0x55;
    fs::write(&object_path, &object).unwrap();

    let stream = fixture
        .reader
        .open(
            fixture.request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Gzip,
        )
        .await
        .unwrap();
    let (emitted, error) = collect_stream(stream).await;
    assert_eq!(error, Some(ArtifactReadStreamError::Corrupt));
    assert!(emitted.len() < object.len());
    assert!(object.len() - emitted.len() <= ARTIFACT_READ_CHUNK_BYTES);
    assert_eq!(
        persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Corrupt
    );
    assert_eq!(
        fixture
            .reader
            .open(
                fixture.request_id.clone(),
                ArtifactKindV4::DownstreamRequest,
                ArtifactReadEncoding::Gzip,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Corrupt
    );
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn preflight_size_mismatch_marks_corrupt_before_streaming() {
    let fixture = fixture(
        "artifact-reader-size.sqlite",
        "cf1cc9e5-12f7-45eb-a020-71a0b742fefc",
        Bytes::from_static(b"size mismatch"),
    )
    .await;
    let object_path = fixture
        .root_path
        .join(fixture.manifest.object_key().unwrap().as_str());
    let mut object = fs::read(&object_path).unwrap();
    object.push(0);
    fs::write(object_path, object).unwrap();
    assert_eq!(
        fixture
            .reader
            .open(
                fixture.request_id.clone(),
                ArtifactKindV4::DownstreamRequest,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Corrupt
    );
    assert_eq!(
        persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Corrupt
    );
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn cancelled_reader_releases_blocking_capacity_without_verification_or_corrupt_state() {
    let fixture = fixture(
        "artifact-reader-cancel.sqlite",
        "df1cc9e5-12f7-45eb-a020-71a0b742fefd",
        Bytes::from(
            (0_u32..700_000)
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    )
    .await;
    let stream = fixture
        .reader
        .open(
            fixture.request_id.clone(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Gzip,
        )
        .await
        .unwrap();
    stream.cancel().await;
    let persisted = persisted(&fixture).await;
    assert_eq!(persisted.object_state, ArtifactObjectStateV4::Present);
    assert_eq!(persisted.last_verified_at, None);
    fixture.writer.close_and_drain().await;
}

#[test]
fn lifecycle_gate_allows_only_open_and_degraded_reads() {
    for (lifecycle, allowed) in [
        (ArtifactRuntimeLifecycle::Starting, false),
        (ArtifactRuntimeLifecycle::Open, true),
        (ArtifactRuntimeLifecycle::Degraded, true),
        (ArtifactRuntimeLifecycle::Draining, false),
        (ArtifactRuntimeLifecycle::Closed, false),
    ] {
        assert_eq!(artifact_lifecycle_allows_read(lifecycle), allowed);
    }
}

#[tokio::test]
async fn s3_gzip_and_identity_reads_commit_verification_before_tail_release() {
    let fixture = s3_fixture(
        "artifact-reader-s3-success.sqlite",
        "1f1cc9e5-12f7-45eb-a020-71a0b742fef1",
        Bytes::from(
            (0_u32..140_000)
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    )
    .await;
    let stored = s3_stored(&fixture);

    let gzip = s3_open(&fixture, ArtifactReadEncoding::Gzip).await.unwrap();
    assert_eq!(gzip.content_length, stored.len() as u64);
    let (gzip, error) = collect_stream(gzip).await;
    assert_eq!(error, None);
    assert_eq!(gzip, stored);

    let identity = s3_open(&fixture, ArtifactReadEncoding::Identity)
        .await
        .unwrap();
    assert_eq!(identity.content_length, fixture.body.len() as u64);
    let (identity, error) = collect_stream(identity).await;
    assert_eq!(error, None);
    assert_eq!(identity, fixture.body);
    let persisted = s3_persisted(&fixture).await;
    assert_eq!(persisted.object_state, ArtifactObjectStateV4::Present);
    assert!(persisted.last_verified_at.is_some());
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_missing_then_exact_restore_converges_missing_back_to_present() {
    let fixture = s3_fixture(
        "artifact-reader-s3-restore.sqlite",
        "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
        Bytes::from_static(b"restore exact s3 bytes"),
    )
    .await;
    let stored = s3_stored(&fixture);
    let key = ObjectKey::parse(fixture.manifest.object_key().unwrap().as_str()).unwrap();
    fixture.memory.delete_blocking(&key).unwrap();
    assert_eq!(
        s3_open(&fixture, ArtifactReadEncoding::Identity)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Missing
    );
    assert_eq!(
        s3_persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Missing
    );

    replace_s3_stored(&fixture, stored);
    let stream = s3_open(&fixture, ArtifactReadEncoding::Identity)
        .await
        .unwrap();
    let (body, error) = collect_stream(stream).await;
    assert_eq!(error, None);
    assert_eq!(body, fixture.body);
    let recovered = s3_persisted(&fixture).await;
    assert_eq!(recovered.object_state, ArtifactObjectStateV4::Present);
    assert!(recovered.last_verified_at.is_some());
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_hash_corruption_withholds_tail_marks_corrupt_and_next_open_is_early() {
    let fixture = s3_fixture(
        "artifact-reader-s3-corrupt.sqlite",
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
        Bytes::from(
            (0_u32..220_000)
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    )
    .await;
    let stored = s3_stored(&fixture);
    let mut corrupt = stored.to_vec();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0x45;
    replace_s3_stored(&fixture, Bytes::from(corrupt));
    let stream = s3_open(&fixture, ArtifactReadEncoding::Gzip).await.unwrap();
    let (emitted, error) = collect_stream(stream).await;
    assert_eq!(error, Some(ArtifactReadStreamError::Corrupt));
    assert!(emitted.len() < stored.len());
    assert!(stored.len() - emitted.len() <= ARTIFACT_READ_CHUNK_BYTES);
    assert_eq!(
        s3_persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Corrupt
    );
    assert_eq!(
        s3_open(&fixture, ArtifactReadEncoding::Gzip)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Corrupt
    );
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_transport_failure_does_not_mark_corrupt_and_degraded_still_reads_history() {
    let faults = FaultScript::new([ScriptedFault {
        operation: ObjectStoreOperation::OpenRead,
        kind: ObjectStoreErrorKind::Transport,
        repeat: 1,
    }]);
    let fixture = s3_fixture_with_faults(
        "artifact-reader-s3-degraded.sqlite",
        "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
        Bytes::from_static(b"read while degraded"),
        faults,
    )
    .await;
    assert_eq!(
        s3_open(&fixture, ArtifactReadEncoding::Identity)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::StorageUnavailable
    );
    assert_eq!(
        s3_persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Present
    );
    let snapshot = fixture.writer.runtime_snapshot();
    assert_eq!(snapshot.lifecycle, ArtifactRuntimeLifecycle::Degraded);
    assert!(!snapshot.accepting);

    let stream = s3_open(&fixture, ArtifactReadEncoding::Identity)
        .await
        .expect("Degraded lifecycle must still attempt historical reads");
    let (body, error) = collect_stream(stream).await;
    assert_eq!(error, None);
    assert_eq!(body, fixture.body);
    assert_eq!(
        s3_persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Present
    );
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_verification_db_failure_keeps_tail_and_returns_storage_unavailable() {
    let fixture = s3_fixture(
        "artifact-reader-s3-db-failure.sqlite",
        "6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
        Bytes::from_static(b"entire body remains inside the final verification tail"),
    )
    .await;
    let artifact = s3_persisted(&fixture).await;
    fixture.database.runtime().close_and_drain().await;
    let stream = fixture
        .reader
        .open_persisted(
            fixture.request_id.clone(),
            artifact,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    let (emitted, error) = collect_stream(stream).await;
    assert!(
        emitted.is_empty(),
        "uncommitted final tail must stay withheld"
    );
    assert_eq!(error, Some(ArtifactReadStreamError::StorageUnavailable));
    assert_eq!(
        fixture.writer.runtime_snapshot().lifecycle,
        ArtifactRuntimeLifecycle::Degraded
    );
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn closed_lifecycle_rejects_s3_before_get_object() {
    let faults = FaultScript::new([ScriptedFault {
        operation: ObjectStoreOperation::OpenRead,
        kind: ObjectStoreErrorKind::Transport,
        repeat: 1,
    }]);
    let fixture = s3_fixture_with_faults(
        "artifact-reader-s3-closed.sqlite",
        "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        Bytes::from_static(b"closed reader"),
        faults,
    )
    .await;
    fixture.writer.close_and_drain().await;
    assert_eq!(
        s3_open(&fixture, ArtifactReadEncoding::Identity)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::StorageUnavailable
    );
    assert_eq!(fixture.faults.remaining(), 1);
}
