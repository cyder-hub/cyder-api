use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use bytes::Bytes;
use flate2::read::GzDecoder;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::service::{
    artifact::{
        ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
        ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectKeyV1, ArtifactObjectWriteSuccess,
        ArtifactPartialReasonV4, ArtifactStagingNonceV1, ArtifactStorageBackendV4,
        CompleteArtifactManifestInputV4, FailedArtifactManifestInputV4,
        PartialArtifactManifestInputV4,
        local::{
            LocalArtifactRoot, LocalArtifactRootPolicy, LocalArtifactScannedEntry,
            LocalArtifactWriteError,
        },
        lower_digest,
    },
    request_evidence::RequestRecordId,
};

const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Default)]
struct MemoryState {
    current: usize,
    high_water: usize,
}

struct MemoryAccount {
    maximum: usize,
    state: Mutex<MemoryState>,
}

impl MemoryAccount {
    fn new(maximum: usize) -> Self {
        Self {
            maximum,
            state: Mutex::new(MemoryState::default()),
        }
    }

    fn snapshot(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap();
        (state.current, state.high_water)
    }
}

impl ArtifactS3MemoryAccount for MemoryAccount {
    fn try_reserve(&self, bytes: usize) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(updated) = state.current.checked_add(bytes) else {
            return false;
        };
        if updated > self.maximum {
            return false;
        }
        state.current = updated;
        state.high_water = state.high_water.max(updated);
        true
    }

    fn release(&self, bytes: usize) {
        let mut state = self.state.lock().unwrap();
        state.current = state.current.checked_sub(bytes).unwrap();
    }
}

struct Upload {
    key: String,
    parts: BTreeMap<i32, Bytes>,
}

#[derive(Default)]
struct StoreState {
    objects: BTreeMap<String, Bytes>,
    uploads: BTreeMap<String, Upload>,
    operations: Vec<ArtifactObjectOperation>,
    fail_once: Option<(ArtifactObjectOperation, ArtifactRuntimeErrorClass)>,
}

#[derive(Default)]
struct InMemoryS3 {
    state: Mutex<StoreState>,
    upload_sequence: AtomicU64,
}

impl InMemoryS3 {
    fn before(&self, operation: ArtifactObjectOperation) -> Result<(), ArtifactS3RuntimeError> {
        let mut state = self.state.lock().unwrap();
        state.operations.push(operation);
        if state
            .fail_once
            .is_some_and(|(expected, _)| expected == operation)
        {
            let (_, class) = state.fail_once.take().unwrap();
            return Err(runtime_error(operation, class));
        }
        Ok(())
    }

    fn script_failure(&self, operation: ArtifactObjectOperation, class: ArtifactRuntimeErrorClass) {
        self.state.lock().unwrap().fail_once = Some((operation, class));
    }

    fn operations(&self) -> Vec<ArtifactObjectOperation> {
        self.state.lock().unwrap().operations.clone()
    }

    fn clear_operations(&self) {
        self.state.lock().unwrap().operations.clear();
    }

    fn active_uploads(&self) -> usize {
        self.state.lock().unwrap().uploads.len()
    }

    fn object(&self, key: &str) -> Option<Bytes> {
        self.state.lock().unwrap().objects.get(key).cloned()
    }

    fn replace_object(&self, key: String, bytes: Bytes) {
        self.state.lock().unwrap().objects.insert(key, bytes);
    }

    fn remove_object(&self, key: &str) {
        self.state.lock().unwrap().objects.remove(key);
    }
}

#[async_trait]
impl ArtifactS3FiniteTransport for InMemoryS3 {
    async fn put_small_if_absent(
        &self,
        key: &ArtifactS3ObjectKey,
        body: Bytes,
    ) -> Result<(), ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::Put)?;
        let mut state = self.state.lock().unwrap();
        if state.objects.contains_key(key.as_str()) {
            return Err(runtime_error(
                ArtifactObjectOperation::Put,
                ArtifactRuntimeErrorClass::Conflict,
            ));
        }
        state.objects.insert(key.as_str().to_string(), body);
        Ok(())
    }

    async fn get_existing_object(
        &self,
        key: &ArtifactS3ObjectKey,
        maximum_bytes: u64,
    ) -> Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::Get)?;
        let state = self.state.lock().unwrap();
        let Some(body) = state.objects.get(key.as_str()) else {
            return Ok(ArtifactS3ExistingObject::Absent);
        };
        if u64::try_from(body.len()).unwrap() > maximum_bytes {
            return Ok(ArtifactS3ExistingObject::Present {
                stored_size_bytes: u64::try_from(body.len()).unwrap(),
                object_sha256: None,
            });
        }
        Ok(ArtifactS3ExistingObject::Present {
            stored_size_bytes: u64::try_from(body.len()).unwrap(),
            object_sha256: Some(lower_digest(Sha256::digest(body))),
        })
    }
}

#[async_trait]
impl ArtifactS3MultipartTransport for InMemoryS3 {
    async fn create_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::CreateMultipart)?;
        let sequence = self.upload_sequence.fetch_add(1, Ordering::Relaxed);
        let upload_id = format!("conformance-upload-{sequence}");
        self.state.lock().unwrap().uploads.insert(
            upload_id.clone(),
            Upload {
                key: key.as_str().to_string(),
                parts: BTreeMap::new(),
            },
        );
        Ok(ArtifactS3MultipartUploadId::new(upload_id).unwrap())
    }

    async fn upload_part(
        &self,
        _key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
        part_number: i32,
        body: Bytes,
    ) -> Result<ArtifactS3PartEtag, ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::UploadPart)?;
        self.state
            .lock()
            .unwrap()
            .uploads
            .get_mut(upload_id.as_str())
            .ok_or_else(|| {
                runtime_error(
                    ArtifactObjectOperation::UploadPart,
                    ArtifactRuntimeErrorClass::NotFound,
                )
            })?
            .parts
            .insert(part_number, body);
        ArtifactS3PartEtag::new(format!("conformance-etag-{part_number}"))
    }

    async fn complete_multipart_if_absent(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
        parts: &[ArtifactS3CompletedPart],
    ) -> Result<(), ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::CompleteMultipart)?;
        let mut state = self.state.lock().unwrap();
        if state.objects.contains_key(key.as_str()) {
            return Err(runtime_error(
                ArtifactObjectOperation::CompleteMultipart,
                ArtifactRuntimeErrorClass::Conflict,
            ));
        }
        let upload = state.uploads.remove(upload_id.as_str()).ok_or_else(|| {
            runtime_error(
                ArtifactObjectOperation::CompleteMultipart,
                ArtifactRuntimeErrorClass::NotFound,
            )
        })?;
        if upload.key != key.as_str() {
            return Err(runtime_error(
                ArtifactObjectOperation::CompleteMultipart,
                ArtifactRuntimeErrorClass::ProtocolIncompatible,
            ));
        }
        let mut object = Vec::new();
        for completed in parts {
            let expected_etag = format!("conformance-etag-{}", completed.part_number());
            if completed.etag() != expected_etag {
                return Err(runtime_error(
                    ArtifactObjectOperation::CompleteMultipart,
                    ArtifactRuntimeErrorClass::ProtocolIncompatible,
                ));
            }
            let part = upload.parts.get(&completed.part_number()).ok_or_else(|| {
                runtime_error(
                    ArtifactObjectOperation::CompleteMultipart,
                    ArtifactRuntimeErrorClass::ProtocolIncompatible,
                )
            })?;
            object.extend_from_slice(part);
        }
        state
            .objects
            .insert(key.as_str().to_string(), Bytes::from(object));
        Ok(())
    }

    async fn abort_multipart(
        &self,
        _key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::AbortMultipart)?;
        self.state
            .lock()
            .unwrap()
            .uploads
            .remove(upload_id.as_str());
        Ok(())
    }
}

struct ReadBody(VecDeque<Bytes>);

#[async_trait]
impl ArtifactS3ReadBody for ReadBody {
    async fn next_chunk(&mut self) -> Result<Option<Bytes>, ArtifactS3RuntimeError> {
        Ok(self.0.pop_front())
    }
}

#[async_trait]
impl ArtifactS3ReadTransport for InMemoryS3 {
    async fn get_object_for_read(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3GetObject, ArtifactS3RuntimeError> {
        self.before(ArtifactObjectOperation::Get)?;
        let Some(body) = self.object(key.as_str()) else {
            return Err(runtime_error(
                ArtifactObjectOperation::Get,
                ArtifactRuntimeErrorClass::NotFound,
            ));
        };
        Ok(ArtifactS3GetObject {
            content_length: i64::try_from(body.len()).ok(),
            body: Box::new(ReadBody(VecDeque::from([body]))),
        })
    }
}

enum Fixture {
    Local {
        _temp: tempfile::TempDir,
        root_path: std::path::PathBuf,
        root: Arc<LocalArtifactRoot>,
        nonce: AtomicU64,
    },
    S3 {
        namespace: ArtifactS3Namespace,
        transport: Arc<InMemoryS3>,
        account: Arc<MemoryAccount>,
    },
}

impl Fixture {
    fn local() -> Self {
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
        Self::Local {
            _temp: temp,
            root_path,
            root,
            nonce: AtomicU64::new(1),
        }
    }

    fn s3() -> Self {
        Self::S3 {
            namespace: namespace(),
            transport: Arc::new(InMemoryS3::default()),
            account: Arc::new(MemoryAccount::new(MEMORY_LIMIT)),
        }
    }

    fn backend(&self) -> ArtifactStorageBackendV4 {
        match self {
            Self::Local { .. } => ArtifactStorageBackendV4::Local,
            Self::S3 { .. } => ArtifactStorageBackendV4::S3,
        }
    }

    async fn write(
        &self,
        request_id: RequestRecordId,
        kind: ArtifactKindV4,
        body: &Bytes,
    ) -> Result<ArtifactObjectWriteSuccess, FixtureWriteError> {
        match self {
            Self::Local { root, nonce, .. } => {
                let sequence = nonce.fetch_add(1, Ordering::Relaxed);
                let mut bytes = [0_u8; 16];
                bytes[8..].copy_from_slice(&sequence.to_be_bytes());
                root.write_artifact(
                    request_id,
                    kind,
                    body,
                    ArtifactStagingNonceV1::from_bytes(bytes),
                )
                .map(|success| ArtifactObjectWriteSuccess {
                    stored_size_bytes: success.stored_size_bytes,
                    content_sha256: success.content_sha256,
                    object_sha256: success.object_sha256,
                    storage_backend: ArtifactStorageBackendV4::Local,
                    object_key: success.final_key.object_key().clone(),
                    reused_existing: success.reused_existing,
                })
                .map_err(|error| match error {
                    LocalArtifactWriteError::ObjectConflict => FixtureWriteError::Conflict,
                    _ => FixtureWriteError::Storage,
                })
            }
            Self::S3 {
                namespace,
                transport,
                account,
            } => {
                let mut writer = ArtifactS3StreamWriter::new(
                    namespace,
                    request_id,
                    kind,
                    Arc::clone(account) as Arc<dyn ArtifactS3MemoryAccount>,
                );
                let cancellation = CancellationToken::new();
                writer
                    .append(transport.as_ref(), body, deadline(), &cancellation)
                    .await
                    .map_err(map_s3_write_error)?;
                writer
                    .finish(transport.as_ref(), deadline(), &cancellation)
                    .await
                    .map_err(map_s3_write_error)
            }
        }
    }

    fn raw_object(&self, key: &ArtifactObjectKeyV1) -> Option<Bytes> {
        match self {
            Self::Local { root_path, .. } => {
                fs::read(root_path.join(key.as_str())).ok().map(Bytes::from)
            }
            Self::S3 {
                namespace,
                transport,
                ..
            } => transport.object(namespace.final_key(key).as_str()),
        }
    }

    async fn read_through_adapter(
        &self,
        request_id: RequestRecordId,
        kind: ArtifactKindV4,
        key: &ArtifactObjectKeyV1,
        expected_stored_size: u64,
    ) -> Option<Bytes> {
        match self {
            Self::Local { .. } => self.raw_object(key),
            Self::S3 {
                namespace,
                transport,
                ..
            } => {
                let read =
                    ArtifactS3SequentialReader::new(namespace.clone(), Duration::from_secs(5))
                        .open(
                            transport.as_ref(),
                            request_id,
                            kind,
                            key,
                            expected_stored_size,
                            deadline(),
                            &CancellationToken::new(),
                        )
                        .await;
                let read = match read {
                    Ok(read) => read,
                    Err(ArtifactS3ReadOpenError::Missing) => return None,
                    Err(error) => panic!("conformance adapter read failed: {error}"),
                };
                let (mut bridge, completion) = read.into_parts();
                let body = tokio::task::spawn_blocking(move || {
                    let mut body = Vec::new();
                    bridge.read_to_end(&mut body).unwrap();
                    Bytes::from(body)
                })
                .await
                .unwrap();
                assert_eq!(completion.wait().await, ArtifactS3ReadPumpOutcome::Complete);
                Some(body)
            }
        }
    }

    fn remove_object(&self, key: &ArtifactObjectKeyV1) {
        match self {
            Self::Local { root_path, .. } => {
                fs::remove_file(root_path.join(key.as_str())).unwrap();
            }
            Self::S3 {
                namespace,
                transport,
                ..
            } => transport.remove_object(namespace.final_key(key).as_str()),
        }
    }

    fn replace_object(&self, key: &ArtifactObjectKeyV1, body: Bytes) {
        match self {
            Self::Local { root_path, .. } => {
                fs::write(root_path.join(key.as_str()), body).unwrap();
            }
            Self::S3 {
                namespace,
                transport,
                ..
            } => transport.replace_object(namespace.final_key(key).as_str().to_string(), body),
        }
    }

    fn assert_resources_released(&self) {
        match self {
            Self::Local { root, .. } => {
                let mut cursor = root.staging_scan_cursor().unwrap();
                loop {
                    let batch = root.scan_batch(&mut cursor, 128).unwrap();
                    assert!(
                        batch
                            .entries
                            .iter()
                            .all(|entry| matches!(entry, LocalArtifactScannedEntry::Structural))
                    );
                    if batch.completed_cycle {
                        break;
                    }
                }
            }
            Self::S3 {
                transport, account, ..
            } => {
                assert_eq!(account.snapshot().0, 0);
                assert_eq!(transport.active_uploads(), 0);
            }
        }
    }

    fn reconcile_test_orphans(&self) {
        let Self::Local { root, .. } = self else {
            return;
        };
        let mut cursor = root.staging_scan_cursor().unwrap();
        loop {
            let batch = root.scan_batch(&mut cursor, 128).unwrap();
            for entry in batch.entries {
                match entry {
                    LocalArtifactScannedEntry::Staging { key, .. } => {
                        root.remove_staging(&key).unwrap();
                    }
                    LocalArtifactScannedEntry::Structural => {}
                    LocalArtifactScannedEntry::Unknown
                    | LocalArtifactScannedEntry::Final { .. } => {
                        panic!("unexpected Local conformance staging entry")
                    }
                }
            }
            if batch.completed_cycle {
                break;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FixtureWriteError {
    Conflict,
    Capacity,
    Runtime(ArtifactRuntimeErrorClass),
    Storage,
}

fn map_s3_write_error(error: ArtifactS3StreamWriteError) -> FixtureWriteError {
    match error {
        ArtifactS3StreamWriteError::CapacityExhausted => FixtureWriteError::Capacity,
        ArtifactS3StreamWriteError::Runtime(error) => {
            if error.class == ArtifactRuntimeErrorClass::Conflict {
                FixtureWriteError::Conflict
            } else {
                FixtureWriteError::Runtime(error.class)
            }
        }
        ArtifactS3StreamWriteError::AbortFailed(error) => FixtureWriteError::Runtime(error.class),
        ArtifactS3StreamWriteError::Codec(_) | ArtifactS3StreamWriteError::Terminal => {
            FixtureWriteError::Storage
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct CaseEvidence {
    raw_object: Bytes,
    stored_size_bytes: i64,
    content_sha256: String,
    object_sha256: String,
    object_key: String,
    manifests_without_backend: Vec<Value>,
}

async fn capture_case(
    fixture: &Fixture,
    request_id: &str,
    kind: ArtifactKindV4,
    body: Bytes,
) -> CaseEvidence {
    let request_id = RequestRecordId::parse(request_id).unwrap();
    let success = fixture
        .write(request_id.clone(), kind, &body)
        .await
        .unwrap();
    assert_eq!(success.storage_backend, fixture.backend());
    let raw_object = fixture.raw_object(&success.object_key).unwrap();
    assert_verified(&raw_object, &body, &success);
    assert_eq!(
        fixture
            .read_through_adapter(
                request_id.clone(),
                kind,
                &success.object_key,
                u64::try_from(success.stored_size_bytes).unwrap(),
            )
            .await,
        Some(raw_object.clone())
    );

    let complete = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        request_id: request_id.clone(),
        artifact_kind: kind,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: i64::try_from(body.len()).unwrap(),
        stored_size_bytes: success.stored_size_bytes,
        content_sha256: success.content_sha256.clone(),
        object_sha256: success.object_sha256.clone(),
        storage_backend: fixture.backend(),
        object_key: success.object_key.clone(),
        captured_at: 1_700_000_020_000,
    })
    .unwrap();
    let partial = ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
        request_id: request_id.clone(),
        artifact_kind: kind,
        partial_reason: ArtifactPartialReasonV4::ExecutionInterrupted,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: i64::try_from(body.len()).unwrap(),
        stored_size_bytes: success.stored_size_bytes,
        content_sha256: success.content_sha256.clone(),
        object_sha256: success.object_sha256.clone(),
        storage_backend: fixture.backend(),
        object_key: success.object_key.clone(),
        captured_at: 1_700_000_020_001,
    })
    .unwrap();
    let failed = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id,
        artifact_kind: kind,
        failure_code: ArtifactFailureCodeV4::WriterUnavailable,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(i64::try_from(body.len()).unwrap()),
        captured_at: 1_700_000_020_002,
    })
    .unwrap();

    CaseEvidence {
        raw_object,
        stored_size_bytes: success.stored_size_bytes,
        content_sha256: success.content_sha256,
        object_sha256: success.object_sha256,
        object_key: success.object_key.as_str().to_string(),
        manifests_without_backend: [complete, partial, failed]
            .into_iter()
            .map(normalize_manifest_backend)
            .collect(),
    }
}

fn normalize_manifest_backend(manifest: ArtifactInitialManifestV4) -> Value {
    let mut value = serde_json::to_value(manifest).unwrap();
    value.as_object_mut().unwrap().remove("storage_backend");
    value
}

fn assert_verified(raw: &[u8], body: &[u8], success: &ArtifactObjectWriteSuccess) {
    assert_eq!(i64::try_from(raw.len()).unwrap(), success.stored_size_bytes);
    assert_eq!(lower_digest(Sha256::digest(raw)), success.object_sha256);
    let mut decoder = GzDecoder::new(raw);
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).unwrap();
    assert_eq!(decoded, body);
    assert_eq!(
        lower_digest(Sha256::digest(&decoded)),
        success.content_sha256
    );
}

fn namespace() -> ArtifactS3Namespace {
    ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("conformance").unwrap())
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

fn runtime_error(
    operation: ArtifactObjectOperation,
    class: ArtifactRuntimeErrorClass,
) -> ArtifactS3RuntimeError {
    let (kind, status, service_code) = match class {
        ArtifactRuntimeErrorClass::Conflict => (
            ArtifactS3FailureKind::Service,
            Some(412),
            ArtifactS3ServiceCode::PreconditionFailed,
        ),
        ArtifactRuntimeErrorClass::NotFound => (
            ArtifactS3FailureKind::Service,
            Some(404),
            ArtifactS3ServiceCode::NoSuchKey,
        ),
        ArtifactRuntimeErrorClass::Timeout => (
            ArtifactS3FailureKind::Timeout,
            None,
            ArtifactS3ServiceCode::Unknown,
        ),
        ArtifactRuntimeErrorClass::ProtocolIncompatible => (
            ArtifactS3FailureKind::Protocol,
            None,
            ArtifactS3ServiceCode::Unknown,
        ),
        _ => (
            ArtifactS3FailureKind::Transport,
            None,
            ArtifactS3ServiceCode::Unknown,
        ),
    };
    ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind,
            http_status: status,
            service_code,
        },
    )
}

fn incompressible_body(size: usize) -> Bytes {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut bytes = vec![0_u8; size];
    for byte in &mut bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    Bytes::from(bytes)
}

#[tokio::test]
async fn local_and_s3_share_one_object_manifest_and_read_conformance_matrix() {
    let local = Fixture::local();
    let s3 = Fixture::s3();
    let cases = [
        (
            "611cc9e5-12f7-45eb-a020-71a0b742fef1",
            ArtifactKindV4::DownstreamRequest,
            Bytes::new(),
        ),
        (
            "621cc9e5-12f7-45eb-a020-71a0b742fef2",
            ArtifactKindV4::UpstreamRequest,
            Bytes::from_static(br#"{"model":"conformance"}"#),
        ),
        (
            "631cc9e5-12f7-45eb-a020-71a0b742fef3",
            ArtifactKindV4::UpstreamResponse,
            Bytes::from_static(br#"{"id":"upstream"}"#),
        ),
        (
            "641cc9e5-12f7-45eb-a020-71a0b742fef4",
            ArtifactKindV4::DownstreamResponse,
            Bytes::from_static(br#"{"id":"downstream"}"#),
        ),
    ];
    for (request_id, kind, body) in cases {
        let local_evidence = capture_case(&local, request_id, kind, body.clone()).await;
        let s3_evidence = capture_case(&s3, request_id, kind, body.clone()).await;
        assert_eq!(local_evidence, s3_evidence);

        let typed_request_id = RequestRecordId::parse(request_id).unwrap();
        let local_reused = local
            .write(typed_request_id.clone(), kind, &body)
            .await
            .unwrap();
        let s3_reused = s3
            .write(typed_request_id.clone(), kind, &body)
            .await
            .unwrap();
        assert!(local_reused.reused_existing);
        assert!(s3_reused.reused_existing);
        let different = Bytes::from_static(b"different-object");
        assert_eq!(
            local
                .write(typed_request_id.clone(), kind, &different)
                .await,
            Err(FixtureWriteError::Conflict)
        );
        assert_eq!(
            s3.write(typed_request_id, kind, &different).await,
            Err(FixtureWriteError::Conflict)
        );
    }
    local.reconcile_test_orphans();
    s3.reconcile_test_orphans();
    local.assert_resources_released();
    s3.assert_resources_released();
}

#[tokio::test]
async fn local_and_s3_match_multipart_bytes_and_missing_corrupt_restore_classification() {
    let local = Fixture::local();
    let s3 = Fixture::s3();
    let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 512 * 1024);
    let request_id = "651cc9e5-12f7-45eb-a020-71a0b742fef5";
    let local_evidence = capture_case(
        &local,
        request_id,
        ArtifactKindV4::UpstreamResponse,
        body.clone(),
    )
    .await;
    let s3_evidence = capture_case(
        &s3,
        request_id,
        ArtifactKindV4::UpstreamResponse,
        body.clone(),
    )
    .await;
    assert_eq!(local_evidence, s3_evidence);

    let key = ArtifactObjectKeyV1::for_request(
        &RequestRecordId::parse(request_id).unwrap(),
        ArtifactKindV4::UpstreamResponse,
    );
    for fixture in [&local, &s3] {
        let original = fixture.raw_object(&key).unwrap();
        fixture.remove_object(&key);
        assert!(fixture.raw_object(&key).is_none(), "missing classification");
        fixture.replace_object(&key, Bytes::from_static(b"corrupt"));
        let corrupt = fixture.raw_object(&key).unwrap();
        assert_ne!(
            lower_digest(Sha256::digest(&corrupt)),
            local_evidence.object_sha256
        );
        fixture.replace_object(&key, original.clone());
        assert_verified(
            &fixture.raw_object(&key).unwrap(),
            &body,
            &ArtifactObjectWriteSuccess {
                stored_size_bytes: local_evidence.stored_size_bytes,
                content_sha256: local_evidence.content_sha256.clone(),
                object_sha256: local_evidence.object_sha256.clone(),
                storage_backend: fixture.backend(),
                object_key: key.clone(),
                reused_existing: false,
            },
        );
        fixture.assert_resources_released();
    }
}

#[tokio::test]
async fn deterministic_s3_fault_script_checks_operation_order_and_releases_all_resources() {
    let transport = Arc::new(InMemoryS3::default());
    let account = Arc::new(MemoryAccount::new(MEMORY_LIMIT));
    let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 256 * 1024);
    let request_id = RequestRecordId::parse("661cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap();
    transport.script_failure(
        ArtifactObjectOperation::UploadPart,
        ArtifactRuntimeErrorClass::Transport,
    );
    let mut writer = ArtifactS3StreamWriter::new(
        &namespace(),
        request_id,
        ArtifactKindV4::DownstreamRequest,
        Arc::clone(&account) as Arc<dyn ArtifactS3MemoryAccount>,
    );
    let cancellation = CancellationToken::new();
    let error = writer
        .append(transport.as_ref(), &body, deadline(), &cancellation)
        .await
        .unwrap_err();
    let ArtifactS3StreamWriteError::Runtime(runtime) = error else {
        panic!("scripted upload fault must stay a typed runtime error")
    };
    assert_eq!(runtime.operation, ArtifactObjectOperation::UploadPart);
    assert_eq!(runtime.class, ArtifactRuntimeErrorClass::Transport);
    assert_eq!(runtime.attempt, 1);
    drop(writer);
    assert_eq!(
        transport.operations(),
        [
            ArtifactObjectOperation::CreateMultipart,
            ArtifactObjectOperation::UploadPart,
            ArtifactObjectOperation::AbortMultipart,
        ]
    );
    assert_eq!(transport.active_uploads(), 0);
    assert_eq!(account.snapshot().0, 0);

    transport.clear_operations();
    let zero_account = Arc::new(MemoryAccount::new(0));
    let mut capacity_writer = ArtifactS3StreamWriter::new(
        &namespace(),
        RequestRecordId::parse("671cc9e5-12f7-45eb-a020-71a0b742fef7").unwrap(),
        ArtifactKindV4::DownstreamResponse,
        Arc::clone(&zero_account) as Arc<dyn ArtifactS3MemoryAccount>,
    );
    assert_eq!(
        capacity_writer
            .append(
                transport.as_ref(),
                &Bytes::from_static(b"capacity"),
                deadline(),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err()
            .to_string(),
        ArtifactS3StreamWriteError::CapacityExhausted.to_string()
    );
    assert!(transport.operations().is_empty());
    assert_eq!(zero_account.snapshot(), (0, 0));
    assert_eq!(transport.active_uploads(), 0);
}
