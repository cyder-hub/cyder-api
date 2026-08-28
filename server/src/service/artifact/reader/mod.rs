use std::{fmt, io::Read, sync::Arc};

use bytes::Bytes;
use chrono::Utc;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactCaptureOutcomeV4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
    ArtifactFailureCodeV4, ArtifactHashingReader, ArtifactKindV4, ArtifactObjectBackend,
    ArtifactObjectKeyV1, ArtifactObjectReadOpenError, ArtifactObjectStateV4,
    ArtifactRuntimeLifecycle, ArtifactS3ReadCompletion, ArtifactS3ReadOpenError,
    ArtifactS3ReadPumpOutcome, ArtifactS3ReadTransport, ArtifactS3SequentialReader,
    ArtifactStorageBackendV4, ArtifactWriter, lower_digest,
};
use {
    cyder_database::{
        request_artifact::PersistedRequestArtifactV4, request_record::RequestRecordRepository,
        runtime::DatabaseRuntime,
    },
    cyder_domain::enums::{ActualResponseMode, RequestOperation},
    cyder_domain::request_evidence::RequestRecordId,
};

pub(crate) const ARTIFACT_READ_CHUNK_BYTES: usize = 64 * 1024;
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
    pub(crate) content_type: ArtifactContentTypeV4,
    pub(crate) source_content_encoding: ArtifactContentEncodingV4,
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
    backend: Arc<ArtifactObjectBackend>,
}

impl ArtifactReader {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        writer: Arc<ArtifactWriter>,
        backend: Arc<ArtifactObjectBackend>,
    ) -> Self {
        Self {
            database,
            writer,
            backend,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn open(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        encoding: ArtifactReadEncoding,
    ) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
        let context = RequestRecordRepository::get_artifact_record_context(
            &self.database,
            request_id.as_str(),
        )
        .await
        .map_err(|error| match error {
            cyder_database::error::PersistenceError::NotFound(_) => {
                ArtifactReadOpenError::RecordNotFound
            }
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
        artifact: PersistedRequestArtifactV4,
        encoding: ArtifactReadEncoding,
    ) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
        if let Some(client) = self.backend.s3_client() {
            let reader = client.sequential_reader();
            let cancellation = CancellationToken::new();
            return self
                .open_s3_persisted_with(
                    &reader,
                    client.as_ref(),
                    request_id,
                    artifact,
                    encoding,
                    client.operation_deadline(),
                    &cancellation,
                )
                .await;
        }
        let prepared =
            self.prepare_persisted(&request_id, &artifact, self.backend.storage_backend())?;
        let permit = self
            .writer
            .acquire_blocking_permit()
            .await
            .ok_or(ArtifactReadOpenError::StorageUnavailable)?;
        let backend = Arc::clone(&self.backend);
        let open_request_id = request_id.clone();
        let artifact_kind = prepared.artifact_kind;
        let object_key = prepared.object_key.clone();
        let expected_stored_size = prepared.expected_stored_size;
        let opened = tokio::task::spawn_blocking(move || {
            let opened = backend.open(
                open_request_id,
                artifact_kind,
                &object_key,
                expected_stored_size,
            );
            (opened, permit)
        })
        .await
        .map_err(|_| ArtifactReadOpenError::StorageUnavailable)?;
        let (opened, permit) = opened;
        let opened = match opened {
            Ok(opened) => opened,
            Err(ArtifactObjectReadOpenError::NotFound) => {
                self.record_missing(&request_id, artifact_kind, prepared.previous_state)
                    .await?;
                return Err(ArtifactReadOpenError::Missing);
            }
            Err(
                ArtifactObjectReadOpenError::SizeMismatch
                | ArtifactObjectReadOpenError::SizeInvalid
                | ArtifactObjectReadOpenError::KeyInvalid,
            ) => {
                self.record_corrupt(&request_id, artifact_kind, prepared.previous_state)
                    .await?;
                return Err(ArtifactReadOpenError::Corrupt);
            }
            Err(_) => {
                self.writer.mark_storage_degraded();
                return Err(ArtifactReadOpenError::StorageUnavailable);
            }
        };
        let (fd, observed_stored_size) = opened.into_parts();
        Ok(self.start_verified_read(
            request_id,
            prepared,
            encoding,
            fd,
            observed_stored_size,
            ArtifactReadSourceCompletion::Local,
            permit,
        ))
    }

    pub(crate) async fn open_s3_persisted_with<T: ArtifactS3ReadTransport + ?Sized>(
        &self,
        s3_reader: &ArtifactS3SequentialReader,
        transport: &T,
        request_id: RequestRecordId,
        artifact: PersistedRequestArtifactV4,
        encoding: ArtifactReadEncoding,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
        let prepared =
            self.prepare_persisted(&request_id, &artifact, ArtifactStorageBackendV4::S3)?;
        let permit = self
            .writer
            .acquire_blocking_permit()
            .await
            .ok_or(ArtifactReadOpenError::StorageUnavailable)?;
        let opened = s3_reader
            .open(
                transport,
                request_id.clone(),
                prepared.artifact_kind,
                &prepared.object_key,
                prepared.expected_stored_size,
                deadline,
                cancellation,
            )
            .await;
        let opened = match opened {
            Ok(opened) => opened,
            Err(ArtifactS3ReadOpenError::Missing) => {
                self.record_missing(&request_id, prepared.artifact_kind, prepared.previous_state)
                    .await?;
                return Err(ArtifactReadOpenError::Missing);
            }
            Err(ArtifactS3ReadOpenError::KeyInvalid | ArtifactS3ReadOpenError::Corrupt) => {
                self.record_corrupt(&request_id, prepared.artifact_kind, prepared.previous_state)
                    .await?;
                return Err(ArtifactReadOpenError::Corrupt);
            }
            Err(ArtifactS3ReadOpenError::Runtime(error)) => {
                if error.class.degrades_storage() {
                    self.writer.record_backend_error(error);
                }
                return Err(ArtifactReadOpenError::StorageUnavailable);
            }
        };
        let (bridge, completion) = opened.into_parts();
        let observed_stored_size = prepared.expected_stored_size;
        Ok(self.start_verified_read(
            request_id,
            prepared,
            encoding,
            bridge,
            observed_stored_size,
            ArtifactReadSourceCompletion::S3(completion),
            permit,
        ))
    }

    fn prepare_persisted(
        &self,
        request_id: &RequestRecordId,
        artifact: &PersistedRequestArtifactV4,
        expected_backend: ArtifactStorageBackendV4,
    ) -> Result<ArtifactPreparedRead, ArtifactReadOpenError> {
        let manifest = &artifact.initial_manifest;
        if manifest.request_id() != request_id {
            return Err(ArtifactReadOpenError::Corrupt);
        }
        let artifact_kind = manifest.artifact_kind();
        if manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Failed {
            return Err(ArtifactReadOpenError::CaptureFailed(
                manifest
                    .failure_code()
                    .expect("failed Artifact manifest must contain a failure code"),
            ));
        }
        if !artifact_lifecycle_allows_read(self.writer.runtime_snapshot().lifecycle) {
            return Err(ArtifactReadOpenError::StorageUnavailable);
        }
        if artifact.object_state == ArtifactObjectStateV4::Corrupt {
            return Err(ArtifactReadOpenError::Corrupt);
        }
        if manifest.storage_backend() != Some(expected_backend) {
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
        Ok(ArtifactPreparedRead {
            artifact_kind,
            object_key: manifest
                .object_key()
                .expect("complete Artifact manifest must contain Object Key")
                .clone(),
            expected_stored_size,
            expected_original_size,
            expected_object_sha256: manifest
                .object_sha256()
                .expect("complete Artifact manifest must contain object hash")
                .to_string(),
            expected_content_sha256: manifest
                .content_sha256()
                .expect("complete Artifact manifest must contain content hash")
                .to_string(),
            previous_state: artifact.object_state,
            content_type: manifest.content_type(),
            source_content_encoding: manifest.content_encoding(),
        })
    }

    async fn record_missing(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        previous_state: ArtifactObjectStateV4,
    ) -> Result<(), ArtifactReadOpenError> {
        if previous_state != ArtifactObjectStateV4::Present {
            return Ok(());
        }
        if RequestRecordRepository::transition_artifact_state(
            &self.database,
            request_id,
            artifact_kind,
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::Missing,
            now_millis(),
        )
        .await
        .is_err()
        {
            self.writer.mark_storage_degraded();
            return Err(ArtifactReadOpenError::StorageUnavailable);
        }
        Ok(())
    }

    async fn record_corrupt(
        &self,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        previous_state: ArtifactObjectStateV4,
    ) -> Result<(), ArtifactReadOpenError> {
        if RequestRecordRepository::transition_artifact_state(
            &self.database,
            request_id,
            artifact_kind,
            previous_state,
            ArtifactObjectStateV4::Corrupt,
            now_millis(),
        )
        .await
        .is_err()
        {
            self.writer.mark_storage_degraded();
            return Err(ArtifactReadOpenError::StorageUnavailable);
        }
        Ok(())
    }

    fn start_verified_read<R: Read + Send + 'static>(
        &self,
        request_id: RequestRecordId,
        prepared: ArtifactPreparedRead,
        encoding: ArtifactReadEncoding,
        reader: R,
        observed_stored_size: u64,
        source_completion: ArtifactReadSourceCompletion,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) -> ArtifactReadStream {
        let database = Arc::clone(&self.database);
        let writer = Arc::clone(&self.writer);
        let content_length = match encoding {
            ArtifactReadEncoding::Gzip => prepared.expected_stored_size,
            ArtifactReadEncoding::Identity => prepared.expected_original_size,
        };
        let content_type = prepared.content_type;
        let source_content_encoding = prepared.source_content_encoding;
        let verifier_expected_original_size = prepared.expected_original_size;
        let verifier_expected_object_sha256 = prepared.expected_object_sha256.clone();
        let verifier_expected_content_sha256 = prepared.expected_content_sha256.clone();
        let (sender, receiver) = mpsc::channel(READ_CHANNEL_CAPACITY);
        let (completion_sender, completion) = oneshot::channel();
        tokio::spawn(async move {
            let verifier_sender = sender.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                match encoding {
                    ArtifactReadEncoding::Gzip => stream_gzip_object(
                        reader,
                        observed_stored_size,
                        &verifier_expected_object_sha256,
                        verifier_sender,
                    ),
                    ArtifactReadEncoding::Identity => stream_identity_object(
                        reader,
                        observed_stored_size,
                        verifier_expected_original_size,
                        &verifier_expected_object_sha256,
                        &verifier_expected_content_sha256,
                        verifier_sender,
                    ),
                }
            })
            .await
            .unwrap_or(BlockingReadOutcome::StorageFailed);

            let source_runtime_error = source_completion.wait().await;
            if let Some(error) = source_runtime_error
                && error.class.degrades_storage()
            {
                writer.record_backend_error(error);
            }

            let at = now_millis();
            let (lifecycle_result, terminal) = match outcome {
                BlockingReadOutcome::Verified(tail) => (
                    RequestRecordRepository::verify_artifact_state(
                        &database,
                        &request_id,
                        prepared.artifact_kind,
                        prepared.previous_state,
                        at,
                    )
                    .await,
                    tail.map(Ok),
                ),
                BlockingReadOutcome::Corrupt => (
                    RequestRecordRepository::transition_artifact_state(
                        &database,
                        &request_id,
                        prepared.artifact_kind,
                        prepared.previous_state,
                        ArtifactObjectStateV4::Corrupt,
                        at,
                    )
                    .await,
                    Some(Err(ArtifactReadStreamError::Corrupt)),
                ),
                BlockingReadOutcome::Cancelled => (Ok(false), None),
                BlockingReadOutcome::StorageFailed => {
                    if source_runtime_error.is_none() {
                        writer.mark_storage_degraded();
                    }
                    (
                        Ok(false),
                        Some(Err(ArtifactReadStreamError::StorageUnavailable)),
                    )
                }
            };
            if lifecycle_result.is_err() {
                writer.mark_storage_degraded();
                let _ = sender
                    .send(Err(ArtifactReadStreamError::StorageUnavailable))
                    .await;
            } else if let Some(terminal) = terminal {
                let _ = sender.send(terminal).await;
            }
            let _ = completion_sender.send(());
        });

        ArtifactReadStream {
            receiver,
            completion,
            content_length,
            encoding,
            content_type,
            source_content_encoding,
        }
    }
}

const fn artifact_lifecycle_allows_read(lifecycle: ArtifactRuntimeLifecycle) -> bool {
    matches!(
        lifecycle,
        ArtifactRuntimeLifecycle::Open | ArtifactRuntimeLifecycle::Degraded
    )
}

struct ArtifactPreparedRead {
    artifact_kind: ArtifactKindV4,
    object_key: ArtifactObjectKeyV1,
    expected_stored_size: u64,
    expected_original_size: u64,
    expected_object_sha256: String,
    expected_content_sha256: String,
    previous_state: ArtifactObjectStateV4,
    content_type: ArtifactContentTypeV4,
    source_content_encoding: ArtifactContentEncodingV4,
}

enum ArtifactReadSourceCompletion {
    Local,
    S3(ArtifactS3ReadCompletion),
}

impl ArtifactReadSourceCompletion {
    async fn wait(self) -> Option<super::ArtifactS3RuntimeError> {
        match self {
            Self::Local => None,
            Self::S3(completion) => match completion.wait().await {
                ArtifactS3ReadPumpOutcome::Runtime(error) => Some(error),
                ArtifactS3ReadPumpOutcome::Complete
                | ArtifactS3ReadPumpOutcome::ConsumerCancelled => None,
            },
        }
    }
}

pub(crate) fn stream_gzip_object<R: Read>(
    reader: R,
    expected_size: u64,
    expected_hash: &str,
    sender: mpsc::Sender<Result<Bytes, ArtifactReadStreamError>>,
) -> BlockingReadOutcome {
    let mut reader = ArtifactHashingReader::new(reader);
    let mut tail = None;
    let mut buffer = [0_u8; ARTIFACT_READ_CHUNK_BYTES];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(_) => return BlockingReadOutcome::StorageFailed,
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
        return BlockingReadOutcome::Corrupt;
    }
    BlockingReadOutcome::Verified(tail)
}

pub(crate) fn stream_identity_object<R: Read>(
    reader: R,
    expected_stored_size: u64,
    expected_original_size: u64,
    expected_object_hash: &str,
    expected_content_hash: &str,
    sender: mpsc::Sender<Result<Bytes, ArtifactReadStreamError>>,
) -> BlockingReadOutcome {
    let reader = ArtifactHashingReader::new(reader);
    let mut decoder = GzDecoder::new(reader);
    let mut tail = None;
    let mut decoded_size = 0_u64;
    let mut content_digest = Sha256::new();
    let mut buffer = [0_u8; ARTIFACT_READ_CHUNK_BYTES];
    loop {
        let count = match decoder.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if gzip_error_is_corrupt(&error) => return BlockingReadOutcome::Corrupt,
            Err(_) => return BlockingReadOutcome::StorageFailed,
        };
        if count == 0 {
            break;
        }
        decoded_size = match decoded_size.checked_add(count as u64) {
            Some(size) if size <= expected_original_size => size,
            _ => return BlockingReadOutcome::Corrupt,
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
        return BlockingReadOutcome::Corrupt;
    }
    BlockingReadOutcome::Verified(tail)
}

fn gzip_error_is_corrupt(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::InvalidData
            | std::io::ErrorKind::InvalidInput
            | std::io::ErrorKind::UnexpectedEof
    )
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

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockingReadOutcome {
    Verified(Option<Bytes>),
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
    CaptureFailed(ArtifactFailureCodeV4),
    #[error("request Artifact object is missing")]
    Missing,
    #[error("request Artifact object is corrupt")]
    Corrupt,
    #[error("request Artifact storage is unavailable")]
    StorageUnavailable,
}

#[cfg(test)]
mod tests;
