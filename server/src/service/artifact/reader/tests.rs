use std::{
    collections::VecDeque,
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;

use super::*;
use {
    crate::config::RequestArtifactConfig,
    crate::service::artifact::{
        ArtifactCaptureRequestV4, ArtifactCodecWriter, ArtifactContentEncodingV4,
        ArtifactContentTypeV4, ArtifactInitialManifestV4, ArtifactS3FailureKind,
        ArtifactS3FailureObservation, ArtifactS3GetObject, ArtifactS3KeyPrefix,
        ArtifactS3Namespace, ArtifactS3ReadBody, ArtifactS3RuntimeError, ArtifactS3ServiceCode,
        CompleteArtifactManifestInputV4,
        local::{LocalArtifactRoot, LocalArtifactRootPolicy, LocalFinalObjectKeyV1},
    },
    cyder_database::{TestDatabase, request_record::models_list_record_fixture},
    cyder_domain::request_evidence::*,
};

struct ReaderFixture {
    _temp: tempfile::TempDir,
    root_path: std::path::PathBuf,
    root: Arc<LocalArtifactRoot>,
    database: TestDatabase,
    writer: Arc<ArtifactWriter>,
    reader: ArtifactReader,
    request_id: RequestRecordId,
    body: Bytes,
    manifest: ArtifactInitialManifestV4,
}

async fn fixture(name: &str, request_id_value: &str, body: Bytes) -> ReaderFixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    let temp = tempfile::tempdir().unwrap();
    let root_path = temp.path().join("artifacts");
    let root = Arc::new(
        LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
            root_path.clone(),
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
            None,
        ))
        .unwrap(),
    );
    let backend = Arc::new(ArtifactObjectBackend::local(Arc::clone(&root)));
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
    let envelope = EvidenceEnvelopeV11::try_new(
        request_id.clone(),
        record,
        Vec::new(),
        vec![manifest.clone()],
    )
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

enum S3ReadAction {
    Object(Bytes),
    Missing,
    Runtime(ArtifactS3FailureKind),
}

struct S3FixtureBody {
    chunks: VecDeque<Bytes>,
}

#[async_trait]
impl ArtifactS3ReadBody for S3FixtureBody {
    async fn next_chunk(&mut self) -> Result<Option<Bytes>, ArtifactS3RuntimeError> {
        Ok(self.chunks.pop_front())
    }
}

struct S3FixtureTransport {
    actions: Mutex<VecDeque<S3ReadAction>>,
    calls: AtomicUsize,
}

impl S3FixtureTransport {
    fn new(actions: impl IntoIterator<Item = S3ReadAction>) -> Self {
        Self {
            actions: Mutex::new(actions.into_iter().collect()),
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Acquire)
    }
}

#[async_trait]
impl ArtifactS3ReadTransport for S3FixtureTransport {
    async fn get_object_for_read(
        &self,
        _key: &super::super::ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3GetObject, ArtifactS3RuntimeError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        match self.actions.lock().unwrap().pop_front().unwrap() {
            S3ReadAction::Object(bytes) => {
                let content_length = Some(i64::try_from(bytes.len()).unwrap());
                let chunks = bytes.chunks(79_919).map(Bytes::copy_from_slice).collect();
                Ok(ArtifactS3GetObject {
                    content_length,
                    body: Box::new(S3FixtureBody { chunks }),
                })
            }
            S3ReadAction::Missing => Err(s3_read_runtime(
                ArtifactS3FailureKind::Service,
                Some(404),
                ArtifactS3ServiceCode::NoSuchKey,
            )),
            S3ReadAction::Runtime(kind) => {
                Err(s3_read_runtime(kind, None, ArtifactS3ServiceCode::Unknown))
            }
        }
    }
}

fn s3_read_runtime(
    kind: ArtifactS3FailureKind,
    status: Option<u16>,
    service_code: ArtifactS3ServiceCode,
) -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        super::super::ArtifactObjectOperation::Get,
        1,
        ArtifactS3FailureObservation {
            kind,
            http_status: status,
            service_code,
        },
    )
}

struct S3ReaderFixture {
    _temp: tempfile::TempDir,
    database: TestDatabase,
    writer: Arc<ArtifactWriter>,
    reader: ArtifactReader,
    s3_reader: ArtifactS3SequentialReader,
    request_id: RequestRecordId,
    body: Bytes,
    stored: Bytes,
}

async fn s3_fixture(name: &str, request_id_value: &str, body: Bytes) -> S3ReaderFixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    let temp = tempfile::tempdir().unwrap();
    let root = Arc::new(
        LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
            temp.path().join("artifacts"),
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
            None,
        ))
        .unwrap(),
    );
    let backend = Arc::new(ArtifactObjectBackend::local(root));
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
    let mut codec = ArtifactCodecWriter::new(Vec::new());
    codec.append(&body).unwrap();
    let (stored, completion) = codec.finish().unwrap();
    let manifest = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        request_id: request_id.clone(),
        artifact_kind: ArtifactKindV4::DownstreamRequest,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: completion.original_size_bytes,
        stored_size_bytes: completion.stored_size_bytes,
        content_sha256: completion.content_sha256,
        object_sha256: completion.object_sha256,
        storage_backend: ArtifactStorageBackendV4::S3,
        object_key: ArtifactObjectKeyV1::for_request(
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        ),
        captured_at: 1_700_000_000_030,
    })
    .unwrap();
    let envelope = EvidenceEnvelopeV11::try_new(
        request_id.clone(),
        models_list_record_fixture(request_id_value, 1_700_000_000_000),
        Vec::new(),
        vec![manifest],
    )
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
        _temp: temp,
        database,
        writer,
        reader,
        s3_reader: ArtifactS3SequentialReader::new(
            ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("reader-tests").unwrap()),
            std::time::Duration::from_secs(5),
        ),
        request_id,
        body,
        stored: Bytes::from(stored),
    }
}

async fn s3_open(
    fixture: &S3ReaderFixture,
    transport: &S3FixtureTransport,
    encoding: ArtifactReadEncoding,
) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
    let artifact = RequestRecordRepository::get_artifact_by_request_and_kind(
        fixture.database.runtime().as_ref(),
        &fixture.request_id,
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    fixture
        .reader
        .open_s3_persisted_with(
            &fixture.s3_reader,
            transport,
            fixture.request_id.clone(),
            artifact,
            encoding,
            Instant::now() + std::time::Duration::from_secs(30),
            &CancellationToken::new(),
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
    let temp = tempfile::tempdir().unwrap();
    let root_path = temp.path().join("artifacts");
    let root = Arc::new(
        LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
            root_path.clone(),
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
            None,
        ))
        .unwrap(),
    );
    let backend = Arc::new(ArtifactObjectBackend::local(Arc::clone(&root)));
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
    let envelope = EvidenceEnvelopeV11::try_new(
        request_id.clone(),
        models_list_record_fixture(request_id_value, 1_700_000_000_000),
        Vec::new(),
        manifests.clone(),
    )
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
    let missing_key = LocalFinalObjectKeyV1::parse_for_request(
        request_id.clone(),
        missing_kind,
        manifests[1].object_key().unwrap().as_str(),
    )
    .unwrap();
    root.remove_final(&missing_key).unwrap();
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
    fixture.root.remove_final(&final_key(&fixture)).unwrap();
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
    let transport = S3FixtureTransport::new([
        S3ReadAction::Object(fixture.stored.clone()),
        S3ReadAction::Object(fixture.stored.clone()),
    ]);

    let gzip = s3_open(&fixture, &transport, ArtifactReadEncoding::Gzip)
        .await
        .unwrap();
    assert_eq!(gzip.content_length, fixture.stored.len() as u64);
    let (gzip, error) = collect_stream(gzip).await;
    assert_eq!(error, None);
    assert_eq!(gzip, fixture.stored);

    let identity = s3_open(&fixture, &transport, ArtifactReadEncoding::Identity)
        .await
        .unwrap();
    assert_eq!(identity.content_length, fixture.body.len() as u64);
    let (identity, error) = collect_stream(identity).await;
    assert_eq!(error, None);
    assert_eq!(identity, fixture.body);
    let persisted = s3_persisted(&fixture).await;
    assert_eq!(persisted.object_state, ArtifactObjectStateV4::Present);
    assert!(persisted.last_verified_at.is_some());
    assert_eq!(transport.calls(), 2);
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
    let transport = S3FixtureTransport::new([
        S3ReadAction::Missing,
        S3ReadAction::Object(fixture.stored.clone()),
    ]);
    assert_eq!(
        s3_open(&fixture, &transport, ArtifactReadEncoding::Identity)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Missing
    );
    assert_eq!(
        s3_persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Missing
    );

    let stream = s3_open(&fixture, &transport, ArtifactReadEncoding::Identity)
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
    let mut corrupt = fixture.stored.to_vec();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0x45;
    let transport = S3FixtureTransport::new([
        S3ReadAction::Object(Bytes::from(corrupt)),
        S3ReadAction::Object(fixture.stored.clone()),
    ]);
    let stream = s3_open(&fixture, &transport, ArtifactReadEncoding::Gzip)
        .await
        .unwrap();
    let (emitted, error) = collect_stream(stream).await;
    assert_eq!(error, Some(ArtifactReadStreamError::Corrupt));
    assert!(emitted.len() < fixture.stored.len());
    assert!(fixture.stored.len() - emitted.len() <= ARTIFACT_READ_CHUNK_BYTES);
    assert_eq!(
        s3_persisted(&fixture).await.object_state,
        ArtifactObjectStateV4::Corrupt
    );
    assert_eq!(
        s3_open(&fixture, &transport, ArtifactReadEncoding::Gzip)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Corrupt
    );
    assert_eq!(transport.calls(), 1, "CORRUPT must reject before GetObject");
    fixture.writer.close_and_drain().await;
}

#[tokio::test]
async fn s3_transport_failure_does_not_mark_corrupt_and_degraded_still_reads_history() {
    let fixture = s3_fixture(
        "artifact-reader-s3-degraded.sqlite",
        "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
        Bytes::from_static(b"read while degraded"),
    )
    .await;
    let transport = S3FixtureTransport::new([
        S3ReadAction::Runtime(ArtifactS3FailureKind::Transport),
        S3ReadAction::Object(fixture.stored.clone()),
    ]);
    assert_eq!(
        s3_open(&fixture, &transport, ArtifactReadEncoding::Identity)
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

    let stream = s3_open(&fixture, &transport, ArtifactReadEncoding::Identity)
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
    let transport = S3FixtureTransport::new([S3ReadAction::Object(fixture.stored.clone())]);
    let stream = fixture
        .reader
        .open_s3_persisted_with(
            &fixture.s3_reader,
            &transport,
            fixture.request_id.clone(),
            artifact,
            ArtifactReadEncoding::Identity,
            Instant::now() + std::time::Duration::from_secs(30),
            &CancellationToken::new(),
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
    let fixture = s3_fixture(
        "artifact-reader-s3-closed.sqlite",
        "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        Bytes::from_static(b"closed reader"),
    )
    .await;
    fixture.writer.close_and_drain().await;
    let transport = S3FixtureTransport::new([S3ReadAction::Object(fixture.stored.clone())]);
    assert_eq!(
        s3_open(&fixture, &transport, ArtifactReadEncoding::Identity)
            .await
            .unwrap_err(),
        ArtifactReadOpenError::StorageUnavailable
    );
    assert_eq!(transport.calls(), 0);
}
