use std::{fmt, io, io::Read, os::fd::OwnedFd, sync::Arc};

use bytes::Bytes;
use chrono::Utc;
use flate2::read::GzDecoder;
use rustix::io::{Errno, read};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

use super::{
    ArtifactCaptureOutcomeV3, ArtifactContentEncodingV3, ArtifactContentTypeV3,
    ArtifactFailureCodeV3, ArtifactKindV3, ArtifactObjectStateV3, ArtifactRuntimeLifecycle,
    ArtifactWriter,
    local::{LocalArtifactReadOpenError, LocalFinalObjectKeyV1},
};
use crate::{
    database::{
        request_artifact::PersistedRequestArtifactV3, request_record::RequestRecordRepository,
        runtime::DatabaseRuntime,
    },
    schema::enum_def::{ActualResponseMode, RequestOperation},
    service::request_evidence::RequestRecordId,
};

const READ_CHUNK_BYTES: usize = 64 * 1024;
const READ_CHANNEL_CAPACITY: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactReadEncoding {
    Gzip,
    #[cfg_attr(not(test), allow(dead_code))]
    Identity,
}

pub(crate) struct ArtifactReadStream {
    receiver: mpsc::Receiver<Result<Bytes, ArtifactReadStreamError>>,
    completion: oneshot::Receiver<()>,
    pub(crate) content_length: u64,
    pub(crate) encoding: ArtifactReadEncoding,
    pub(crate) content_type: ArtifactContentTypeV3,
    pub(crate) source_content_encoding: ArtifactContentEncodingV3,
}

impl ArtifactReadStream {
    pub(crate) async fn next_chunk(&mut self) -> Option<Result<Bytes, ArtifactReadStreamError>> {
        self.receiver.recv().await
    }

    pub(crate) async fn wait_finished(self) {
        let _ = self.completion.await;
    }

    #[cfg(test)]
    pub(crate) async fn cancel(self) {
        drop(self.receiver);
        let _ = self.completion.await;
    }
}

impl fmt::Debug for ArtifactReadStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactReadStream")
            .field("content_length", &self.content_length)
            .field("encoding", &self.encoding)
            .field("content_type", &self.content_type)
            .field("source_content_encoding", &self.source_content_encoding)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) struct ArtifactReader {
    database: Arc<DatabaseRuntime>,
    writer: Arc<ArtifactWriter>,
}

impl ArtifactReader {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, writer: Arc<ArtifactWriter>) -> Self {
        Self { database, writer }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn open(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV3,
        encoding: ArtifactReadEncoding,
    ) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
        let context = RequestRecordRepository::get_artifact_record_context(
            &self.database,
            request_id.as_str(),
        )
        .await
        .map_err(|error| match error {
            crate::controller::BaseError::NotFound(_) => ArtifactReadOpenError::RecordNotFound,
            _ => ArtifactReadOpenError::StorageUnavailable,
        })?;
        let artifact = context
            .artifacts
            .into_iter()
            .find(|artifact| artifact.initial_manifest.artifact_kind() == artifact_kind)
            .ok_or(ArtifactReadOpenError::StageNotFormed {
                operation: context.operation,
                actual_response_mode: context.actual_response_mode,
                downstream_http_status: context.downstream_http_status,
            })?;
        self.open_persisted(request_id, artifact, encoding).await
    }

    pub(crate) async fn open_persisted(
        &self,
        request_id: RequestRecordId,
        artifact: PersistedRequestArtifactV3,
        encoding: ArtifactReadEncoding,
    ) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
        let manifest = &artifact.initial_manifest;
        if manifest.request_id() != &request_id {
            return Err(ArtifactReadOpenError::Corrupt);
        }
        let artifact_kind = manifest.artifact_kind();
        if manifest.capture_outcome() == ArtifactCaptureOutcomeV3::Failed {
            return Err(ArtifactReadOpenError::CaptureFailed(
                manifest
                    .failure_code()
                    .expect("failed Artifact manifest must contain a failure code"),
            ));
        }
        if !matches!(
            self.writer.runtime_snapshot().lifecycle,
            ArtifactRuntimeLifecycle::Open | ArtifactRuntimeLifecycle::Degraded
        ) {
            return Err(ArtifactReadOpenError::StorageUnavailable);
        }
        if artifact.object_state == ArtifactObjectStateV3::Corrupt {
            return Err(ArtifactReadOpenError::Corrupt);
        }
        let expected_stored_size = u64::try_from(
            manifest
                .stored_size_bytes()
                .expect("complete Artifact manifest must contain stored size"),
        )
        .map_err(|_| ArtifactReadOpenError::Corrupt)?;
        let expected_original_size = u64::try_from(
            manifest
                .original_size_bytes()
                .expect("complete Artifact manifest must contain original size"),
        )
        .map_err(|_| ArtifactReadOpenError::Corrupt)?;
        let final_key = LocalFinalObjectKeyV1::parse_for_request(
            request_id.clone(),
            artifact_kind,
            manifest
                .object_key()
                .expect("complete Artifact manifest must contain Object Key")
                .as_str(),
        )
        .map_err(|_| ArtifactReadOpenError::Corrupt)?;
        let permit = self
            .writer
            .acquire_blocking_permit()
            .await
            .ok_or(ArtifactReadOpenError::StorageUnavailable)?;
        let root = Arc::clone(&self.writer.root);
        let opened = tokio::task::spawn_blocking(move || {
            let opened = root.open_object_for_read(&final_key, expected_stored_size);
            (opened, permit)
        })
        .await
        .map_err(|_| ArtifactReadOpenError::StorageUnavailable)?;
        let (opened, permit) = opened;
        let opened = match opened {
            Ok(opened) => opened,
            Err(LocalArtifactReadOpenError::NotFound) => {
                if artifact.object_state == ArtifactObjectStateV3::Present {
                    RequestRecordRepository::transition_artifact_state(
                        &self.database,
                        &request_id,
                        artifact_kind,
                        ArtifactObjectStateV3::Present,
                        ArtifactObjectStateV3::Missing,
                        now_millis(),
                    )
                    .await
                    .map_err(|_| ArtifactReadOpenError::StorageUnavailable)?;
                }
                return Err(ArtifactReadOpenError::Missing);
            }
            Err(
                LocalArtifactReadOpenError::SizeMismatch | LocalArtifactReadOpenError::SizeInvalid,
            ) => {
                RequestRecordRepository::transition_artifact_state(
                    &self.database,
                    &request_id,
                    artifact_kind,
                    artifact.object_state,
                    ArtifactObjectStateV3::Corrupt,
                    now_millis(),
                )
                .await
                .map_err(|_| ArtifactReadOpenError::StorageUnavailable)?;
                return Err(ArtifactReadOpenError::Corrupt);
            }
            Err(_) => {
                self.writer.mark_storage_degraded();
                return Err(ArtifactReadOpenError::StorageUnavailable);
            }
        };
        let (fd, observed_stored_size) = opened.into_parts();
        let expected_object_sha256 = manifest
            .object_sha256()
            .expect("complete Artifact manifest must contain object hash")
            .to_string();
        let expected_content_sha256 = manifest
            .content_sha256()
            .expect("complete Artifact manifest must contain content hash")
            .to_string();
        let previous_state = artifact.object_state;
        let database = Arc::clone(&self.database);
        let writer = Arc::clone(&self.writer);
        let (sender, receiver) = mpsc::channel(READ_CHANNEL_CAPACITY);
        let (completion_sender, completion) = oneshot::channel();
        tokio::spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                match encoding {
                    ArtifactReadEncoding::Gzip => stream_gzip_object(
                        fd,
                        observed_stored_size,
                        &expected_object_sha256,
                        sender,
                    ),
                    ArtifactReadEncoding::Identity => stream_identity_object(
                        fd,
                        observed_stored_size,
                        expected_original_size,
                        &expected_object_sha256,
                        &expected_content_sha256,
                        sender,
                    ),
                }
            })
            .await
            .unwrap_or(BlockingReadOutcome::StorageFailed);

            let at = now_millis();
            let lifecycle_result = match outcome {
                BlockingReadOutcome::Verified => {
                    RequestRecordRepository::verify_artifact_state(
                        &database,
                        &request_id,
                        artifact_kind,
                        previous_state,
                        at,
                    )
                    .await
                }
                BlockingReadOutcome::Corrupt => {
                    RequestRecordRepository::transition_artifact_state(
                        &database,
                        &request_id,
                        artifact_kind,
                        previous_state,
                        ArtifactObjectStateV3::Corrupt,
                        at,
                    )
                    .await
                }
                BlockingReadOutcome::Cancelled => Ok(false),
                BlockingReadOutcome::StorageFailed => {
                    writer.mark_storage_degraded();
                    Ok(false)
                }
            };
            if lifecycle_result.is_err() {
                writer.mark_storage_degraded();
            }
            let _ = completion_sender.send(());
        });

        Ok(ArtifactReadStream {
            receiver,
            completion,
            content_length: match encoding {
                ArtifactReadEncoding::Gzip => expected_stored_size,
                ArtifactReadEncoding::Identity => expected_original_size,
            },
            encoding,
            content_type: manifest.content_type(),
            source_content_encoding: manifest.content_encoding(),
        })
    }
}

fn stream_gzip_object(
    fd: OwnedFd,
    expected_size: u64,
    expected_hash: &str,
    sender: mpsc::Sender<Result<Bytes, ArtifactReadStreamError>>,
) -> BlockingReadOutcome {
    let mut reader = HashingFdReader::new(fd);
    let mut tail = None;
    let mut buffer = [0_u8; READ_CHUNK_BYTES];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(_) => {
                return send_terminal_error(&sender, ArtifactReadStreamError::StorageUnavailable);
            }
        };
        if count == 0 {
            break;
        }
        if !push_tail(&sender, &mut tail, Bytes::copy_from_slice(&buffer[..count])) {
            return BlockingReadOutcome::Cancelled;
        }
    }
    let (observed_size, observed_hash) = reader.finish();
    if observed_size != expected_size || observed_hash != expected_hash {
        return send_terminal_error(&sender, ArtifactReadStreamError::Corrupt);
    }
    if let Some(tail) = tail
        && sender.blocking_send(Ok(tail)).is_err()
    {
        return BlockingReadOutcome::Cancelled;
    }
    BlockingReadOutcome::Verified
}

fn stream_identity_object(
    fd: OwnedFd,
    expected_stored_size: u64,
    expected_original_size: u64,
    expected_object_hash: &str,
    expected_content_hash: &str,
    sender: mpsc::Sender<Result<Bytes, ArtifactReadStreamError>>,
) -> BlockingReadOutcome {
    let reader = HashingFdReader::new(fd);
    let mut decoder = GzDecoder::new(reader);
    let mut tail = None;
    let mut decoded_size = 0_u64;
    let mut content_digest = Sha256::new();
    let mut buffer = [0_u8; READ_CHUNK_BYTES];
    loop {
        let count = match decoder.read(&mut buffer) {
            Ok(count) => count,
            Err(_) => return send_terminal_error(&sender, ArtifactReadStreamError::Corrupt),
        };
        if count == 0 {
            break;
        }
        decoded_size = match decoded_size.checked_add(count as u64) {
            Some(size) if size <= expected_original_size => size,
            _ => return send_terminal_error(&sender, ArtifactReadStreamError::Corrupt),
        };
        content_digest.update(&buffer[..count]);
        if !push_tail(&sender, &mut tail, Bytes::copy_from_slice(&buffer[..count])) {
            return BlockingReadOutcome::Cancelled;
        }
    }
    let reader = decoder.into_inner();
    let (observed_stored_size, observed_hash) = reader.finish();
    let observed_content_hash = lower_digest(content_digest.finalize());
    if decoded_size != expected_original_size
        || observed_stored_size != expected_stored_size
        || observed_hash != expected_object_hash
        || observed_content_hash != expected_content_hash
    {
        return send_terminal_error(&sender, ArtifactReadStreamError::Corrupt);
    }
    if let Some(tail) = tail
        && sender.blocking_send(Ok(tail)).is_err()
    {
        return BlockingReadOutcome::Cancelled;
    }
    BlockingReadOutcome::Verified
}

fn push_tail(
    sender: &mpsc::Sender<Result<Bytes, ArtifactReadStreamError>>,
    tail: &mut Option<Bytes>,
    next: Bytes,
) -> bool {
    if let Some(previous) = tail.replace(next)
        && sender.blocking_send(Ok(previous)).is_err()
    {
        return false;
    }
    true
}

fn send_terminal_error(
    sender: &mpsc::Sender<Result<Bytes, ArtifactReadStreamError>>,
    error: ArtifactReadStreamError,
) -> BlockingReadOutcome {
    if sender.blocking_send(Err(error)).is_err() {
        BlockingReadOutcome::Cancelled
    } else {
        match error {
            ArtifactReadStreamError::Corrupt => BlockingReadOutcome::Corrupt,
            ArtifactReadStreamError::StorageUnavailable => BlockingReadOutcome::StorageFailed,
        }
    }
}

struct HashingFdReader {
    fd: OwnedFd,
    digest: Sha256,
    observed_size: u64,
}

impl HashingFdReader {
    fn new(fd: OwnedFd) -> Self {
        Self {
            fd,
            digest: Sha256::new(),
            observed_size: 0,
        }
    }

    fn finish(self) -> (u64, String) {
        (self.observed_size, lower_digest(self.digest.finalize()))
    }
}

impl Read for HashingFdReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = read(&self.fd, &mut *buffer).map_err(errno_to_io)?;
        self.digest.update(&buffer[..count]);
        self.observed_size = self
            .observed_size
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("Local Artifact read size overflow"))?;
        Ok(count)
    }
}

fn errno_to_io(errno: Errno) -> io::Error {
    io::Error::from_raw_os_error(errno.raw_os_error())
}

fn lower_digest(digest: impl AsRef<[u8]>) -> String {
    const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(char::from(LOWER_HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(LOWER_HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockingReadOutcome {
    Verified,
    Corrupt,
    Cancelled,
    StorageFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactReadStreamError {
    #[error("request Artifact object is corrupt")]
    Corrupt,
    #[error("request Artifact storage is unavailable")]
    StorageUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactReadOpenError {
    #[error("request record was not found")]
    RecordNotFound,
    #[error("request Artifact stage was not formed")]
    StageNotFormed {
        operation: RequestOperation,
        actual_response_mode: ActualResponseMode,
        downstream_http_status: Option<i32>,
    },
    #[error("request Artifact capture failed")]
    CaptureFailed(ArtifactFailureCodeV3),
    #[error("request Artifact object is missing")]
    Missing,
    #[error("request Artifact object is corrupt")]
    Corrupt,
    #[error("request Artifact storage is unavailable")]
    StorageUnavailable,
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc};

    use super::*;
    use crate::{
        config::RequestArtifactConfig,
        database::{TestDatabase, request_record::models_list_record_fixture},
        service::{
            artifact::{
                ArtifactCaptureRequestV3, ArtifactContentEncodingV3, ArtifactContentTypeV3,
                ArtifactInitialManifestV3,
                local::{LocalArtifactRoot, LocalArtifactRootPolicy},
            },
            request_evidence::EvidenceEnvelopeV6,
        },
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
        manifest: ArtifactInitialManifestV3,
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
        let writer = Arc::new(
            ArtifactWriter::start(
                Arc::clone(&root),
                RequestArtifactConfig {
                    min_free_bytes: 1,
                    min_free_percent: 1,
                    worker_concurrency: 2,
                    ..RequestArtifactConfig::default()
                },
            )
            .await,
        );
        let request_id = RequestRecordId::parse(request_id_value).unwrap();
        let manifest = writer
            .capture(
                ArtifactCaptureRequestV3::try_new(
                    request_id_value,
                    ArtifactKindV3::DownstreamRequest,
                    ArtifactContentTypeV3::Json,
                    ArtifactContentEncodingV3::Identity,
                    body.clone(),
                    1_700_000_000_030,
                )
                .unwrap(),
            )
            .resolve()
            .await
            .unwrap();
        let record = models_list_record_fixture(request_id_value, 1_700_000_000_000);
        let envelope = EvidenceEnvelopeV6::try_new(
            request_id.clone(),
            record,
            Vec::new(),
            vec![manifest.clone()],
        )
        .unwrap();
        RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
            .await
            .unwrap();
        let reader = ArtifactReader::new(database.runtime(), Arc::clone(&writer));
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
            ArtifactKindV3::DownstreamRequest,
            fixture.manifest.object_key().unwrap().as_str(),
        )
        .unwrap()
    }

    async fn persisted(
        fixture: &ReaderFixture,
    ) -> crate::database::request_artifact::PersistedRequestArtifactV3 {
        RequestRecordRepository::get_artifact_by_request_and_kind(
            fixture.database.runtime().as_ref(),
            &fixture.request_id,
            ArtifactKindV3::DownstreamRequest,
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
                ArtifactKindV3::DownstreamRequest,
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
                ArtifactKindV3::DownstreamRequest,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap();
        assert_eq!(identity.content_length, fixture.body.len() as u64);
        let (identity_bytes, error) = collect_stream(identity).await;
        assert_eq!(error, None);
        assert_eq!(identity_bytes, fixture.body);
        let persisted = persisted(&fixture).await;
        assert_eq!(persisted.object_state, ArtifactObjectStateV3::Present);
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
        let writer = Arc::new(
            ArtifactWriter::start(
                Arc::clone(&root),
                RequestArtifactConfig {
                    min_free_bytes: 1,
                    min_free_percent: 1,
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
        for (index, kind) in ArtifactKindV3::ALL.into_iter().enumerate() {
            let body = Bytes::from(format!("finite-stage-{index}"));
            let manifest = writer
                .capture(
                    ArtifactCaptureRequestV3::try_new(
                        request_id_value,
                        kind,
                        ArtifactContentTypeV3::Json,
                        ArtifactContentEncodingV3::Identity,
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
        let envelope = EvidenceEnvelopeV6::try_new(
            request_id.clone(),
            models_list_record_fixture(request_id_value, 1_700_000_000_000),
            Vec::new(),
            manifests.clone(),
        )
        .unwrap();
        RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
            .await
            .unwrap();
        let reader = ArtifactReader::new(database.runtime(), Arc::clone(&writer));

        for ((kind, body), manifest) in ArtifactKindV3::ALL.into_iter().zip(&bodies).zip(&manifests)
        {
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

        let missing_kind = ArtifactKindV3::UpstreamRequest;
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

        let corrupt_kind = ArtifactKindV3::UpstreamResponse;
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
            ArtifactObjectStateV3::Missing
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
            ArtifactObjectStateV3::Corrupt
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
                    ArtifactKindV3::DownstreamRequest,
                    ArtifactReadEncoding::Identity,
                )
                .await
                .unwrap_err(),
            ArtifactReadOpenError::Missing
        );
        assert_eq!(
            persisted(&fixture).await.object_state,
            ArtifactObjectStateV3::Missing
        );

        let recreated = fixture
            .writer
            .capture(
                ArtifactCaptureRequestV3::try_new(
                    fixture.request_id.as_str(),
                    ArtifactKindV3::DownstreamRequest,
                    ArtifactContentTypeV3::Json,
                    ArtifactContentEncodingV3::Identity,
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
                ArtifactKindV3::DownstreamRequest,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap();
        let (bytes, error) = collect_stream(stream).await;
        assert_eq!(error, None);
        assert_eq!(bytes, fixture.body);
        let recovered = persisted(&fixture).await;
        assert_eq!(recovered.object_state, ArtifactObjectStateV3::Present);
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
                ArtifactKindV3::DownstreamRequest,
                ArtifactReadEncoding::Gzip,
            )
            .await
            .unwrap();
        let (emitted, error) = collect_stream(stream).await;
        assert_eq!(error, Some(ArtifactReadStreamError::Corrupt));
        assert!(emitted.len() < object.len());
        assert!(object.len() - emitted.len() <= READ_CHUNK_BYTES);
        assert_eq!(
            persisted(&fixture).await.object_state,
            ArtifactObjectStateV3::Corrupt
        );
        assert_eq!(
            fixture
                .reader
                .open(
                    fixture.request_id.clone(),
                    ArtifactKindV3::DownstreamRequest,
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
                    ArtifactKindV3::DownstreamRequest,
                    ArtifactReadEncoding::Identity,
                )
                .await
                .unwrap_err(),
            ArtifactReadOpenError::Corrupt
        );
        assert_eq!(
            persisted(&fixture).await.object_state,
            ArtifactObjectStateV3::Corrupt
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
                ArtifactKindV3::DownstreamRequest,
                ArtifactReadEncoding::Gzip,
            )
            .await
            .unwrap();
        stream.cancel().await;
        let persisted = persisted(&fixture).await;
        assert_eq!(persisted.object_state, ArtifactObjectStateV3::Present);
        assert_eq!(persisted.last_verified_at, None);
        fixture.writer.close_and_drain().await;
    }
}
