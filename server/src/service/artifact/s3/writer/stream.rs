use std::{
    fmt,
    future::Future,
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use thiserror::Error;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::super::{
    ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3FailureKind,
    ArtifactS3FailureObservation, ArtifactS3MultipartUploadId, ArtifactS3Namespace,
    ArtifactS3ObjectKey, ArtifactS3RuntimeError, ArtifactS3ServiceCode,
};
use super::{
    ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES, ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES,
    finite::{
        ArtifactS3FiniteTransport, ArtifactS3FiniteWriteError, ArtifactS3PreparedObject,
        publish_prepared_small, put_result_may_be_uncertain, verify_expected_existing,
    },
};
use crate::domain::request_evidence::RequestRecordId;
use crate::service::artifact::{
    ArtifactCodecCompletion, ArtifactCodecError, ArtifactCodecWriter, ArtifactKindV4,
    ArtifactObjectWriteSuccess, ArtifactStorageBackendV4,
};

const ARTIFACT_S3_MAX_MULTIPART_PARTS: i32 = 10_000;

/// Shared compressed-byte budget used by every active S3 stream session.
/// Implementations must make `try_reserve` and `release` one atomic accounting
/// boundary so an unfilled part and an in-flight part cannot escape the same
/// process-wide limit.
pub(crate) trait ArtifactS3MemoryAccount: Send + Sync {
    fn try_reserve(&self, bytes: usize) -> bool;
    fn release(&self, bytes: usize);
}

struct ArtifactS3MemoryLease {
    account: Arc<dyn ArtifactS3MemoryAccount>,
    bytes: usize,
}

impl ArtifactS3MemoryLease {
    fn empty(account: Arc<dyn ArtifactS3MemoryAccount>) -> Self {
        Self { account, bytes: 0 }
    }

    fn grow_by(&mut self, bytes: usize) -> Result<(), ArtifactS3StreamWriteError> {
        if bytes == 0 {
            return Ok(());
        }
        let updated = self
            .bytes
            .checked_add(bytes)
            .ok_or(ArtifactS3StreamWriteError::CapacityExhausted)?;
        if !self.account.try_reserve(bytes) {
            return Err(ArtifactS3StreamWriteError::CapacityExhausted);
        }
        self.bytes = updated;
        Ok(())
    }

    fn split_to(&mut self, bytes: usize) -> Self {
        assert!(bytes <= self.bytes, "Artifact S3 memory lease underflow");
        self.bytes -= bytes;
        Self {
            account: Arc::clone(&self.account),
            bytes,
        }
    }
}

impl Drop for ArtifactS3MemoryLease {
    fn drop(&mut self) {
        self.account.release(self.bytes);
        self.bytes = 0;
    }
}

pub(super) struct ArtifactS3PartBuffer {
    pub(super) bytes: BytesMut,
    lease: ArtifactS3MemoryLease,
    capacity_exhausted: Arc<AtomicBool>,
}

impl ArtifactS3PartBuffer {
    pub(super) fn new(
        account: Arc<dyn ArtifactS3MemoryAccount>,
        capacity_exhausted: Arc<AtomicBool>,
    ) -> Self {
        Self {
            bytes: BytesMut::new(),
            lease: ArtifactS3MemoryLease::empty(account),
            capacity_exhausted,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(super) fn take_prefix(&mut self, bytes: usize) -> ArtifactS3BufferedPart {
        assert!(
            bytes <= self.bytes.len(),
            "Artifact S3 part buffer underflow"
        );
        ArtifactS3BufferedPart {
            bytes: self.bytes.split_to(bytes).freeze(),
            _lease: self.lease.split_to(bytes),
        }
    }

    pub(super) fn take_all(&mut self) -> ArtifactS3BufferedPart {
        self.take_prefix(self.len())
    }

    fn take_capacity_error(&mut self) -> bool {
        self.capacity_exhausted.swap(false, Ordering::AcqRel)
    }
}

impl Write for ArtifactS3PartBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.lease.grow_by(bytes.len()).is_err() {
            self.capacity_exhausted.store(true, Ordering::Release);
            return Err(io::Error::other(
                "Artifact S3 compressed-byte budget exhausted",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) struct ArtifactS3BufferedPart {
    pub(super) bytes: Bytes,
    _lease: ArtifactS3MemoryLease,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3PartEtag(Zeroizing<String>);

impl ArtifactS3PartEtag {
    pub(crate) fn new(value: impl Into<String>) -> Result<Self, ArtifactS3RuntimeError> {
        let value = value.into();
        if value.is_empty() {
            Err(protocol_runtime_error(ArtifactObjectOperation::UploadPart))
        } else {
            Ok(Self(Zeroizing::new(value)))
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for ArtifactS3PartEtag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3PartEtag(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtifactS3CompletedPart {
    part_number: i32,
    etag: ArtifactS3PartEtag,
}

impl ArtifactS3CompletedPart {
    pub(crate) const fn new(part_number: i32, etag: ArtifactS3PartEtag) -> Self {
        Self { part_number, etag }
    }

    pub(crate) const fn part_number(&self) -> i32 {
        self.part_number
    }

    pub(crate) fn etag(&self) -> &str {
        self.etag.as_str()
    }
}

impl fmt::Debug for ArtifactS3CompletedPart {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3CompletedPart")
            .field("part_number", &self.part_number)
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub(crate) trait ArtifactS3MultipartTransport: ArtifactS3FiniteTransport {
    async fn create_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3RuntimeError>;

    async fn upload_part(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
        part_number: i32,
        body: Bytes,
    ) -> Result<ArtifactS3PartEtag, ArtifactS3RuntimeError>;

    async fn complete_multipart_if_absent(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
        parts: &[ArtifactS3CompletedPart],
    ) -> Result<(), ArtifactS3RuntimeError>;

    async fn abort_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3RuntimeError>;
}

pub(crate) struct ArtifactS3StreamWriter {
    namespace: ArtifactS3Namespace,
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV4,
    logical_key: crate::domain::request_evidence::ArtifactObjectKeyV1,
    physical_key: ArtifactS3ObjectKey,
    codec: Option<ArtifactCodecWriter<ArtifactS3PartBuffer>>,
    capacity_exhausted: Arc<AtomicBool>,
    upload_id: Option<ArtifactS3MultipartUploadId>,
    completed_parts: Vec<ArtifactS3CompletedPart>,
    terminal: bool,
}

impl ArtifactS3StreamWriter {
    pub(crate) fn new(
        namespace: &ArtifactS3Namespace,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        memory_account: Arc<dyn ArtifactS3MemoryAccount>,
    ) -> Self {
        let logical_key = crate::domain::request_evidence::ArtifactObjectKeyV1::for_request(
            &request_id,
            artifact_kind,
        );
        let physical_key = namespace.final_key(&logical_key);
        let capacity_exhausted = Arc::new(AtomicBool::new(false));
        Self {
            namespace: namespace.clone(),
            request_id,
            artifact_kind,
            logical_key,
            physical_key,
            codec: Some(ArtifactCodecWriter::new(ArtifactS3PartBuffer::new(
                memory_account,
                Arc::clone(&capacity_exhausted),
            ))),
            capacity_exhausted,
            upload_id: None,
            completed_parts: Vec::new(),
            terminal: false,
        }
    }

    pub(crate) fn original_size_bytes(&self) -> i64 {
        self.codec
            .as_ref()
            .map_or(0, ArtifactCodecWriter::original_size_bytes)
    }

    pub(crate) async fn append<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        bytes: &Bytes,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        if self.terminal {
            return Err(ArtifactS3StreamWriteError::Terminal);
        }
        let result = self
            .append_inner(transport, bytes, deadline, cancellation)
            .await;
        if let Err(error) = result {
            self.terminal = true;
            return Err(self.cleanup_error(transport, deadline, error).await);
        }
        Ok(())
    }

    async fn append_inner<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        bytes: &Bytes,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        for slice in bytes.chunks(ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES) {
            let codec = self
                .codec
                .as_mut()
                .ok_or(ArtifactS3StreamWriteError::Terminal)?;
            if let Err(error) = codec.append(slice) {
                return if codec.output_mut().take_capacity_error() {
                    Err(ArtifactS3StreamWriteError::CapacityExhausted)
                } else {
                    Err(ArtifactS3StreamWriteError::Codec(error))
                };
            }
            self.upload_ready_codec_parts(transport, deadline, cancellation)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn finish<T: ArtifactS3MultipartTransport>(
        mut self,
        transport: &T,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactObjectWriteSuccess, ArtifactS3StreamWriteError> {
        if self.terminal {
            return Err(ArtifactS3StreamWriteError::Terminal);
        }
        self.terminal = true;
        let codec = self
            .codec
            .take()
            .ok_or(ArtifactS3StreamWriteError::Terminal)?;
        let (mut buffer, completion) = match codec.finish() {
            Ok(result) => result,
            Err(error) => {
                let error = if self.capacity_exhausted.swap(false, Ordering::AcqRel) {
                    ArtifactS3StreamWriteError::CapacityExhausted
                } else {
                    ArtifactS3StreamWriteError::Codec(error)
                };
                return Err(self.cleanup_error(transport, deadline, error).await);
            }
        };

        if self.upload_id.is_none() && buffer.len() < ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES {
            let ArtifactS3BufferedPart {
                bytes,
                _lease: memory_lease,
            } = buffer.take_all();
            let prepared = ArtifactS3PreparedObject { bytes, completion };
            let result = bounded_operation(
                publish_prepared_small(
                    transport,
                    &self.namespace,
                    self.request_id.clone(),
                    self.artifact_kind,
                    prepared,
                ),
                ArtifactObjectOperation::Put,
                deadline,
                cancellation,
            )
            .await;
            drop(memory_lease);
            return result
                .map_err(ArtifactS3StreamWriteError::Runtime)?
                .map_err(ArtifactS3StreamWriteError::from_finite);
        }

        if let Err(error) = self
            .upload_ready_buffer_parts(transport, &mut buffer, true, deadline, cancellation)
            .await
        {
            return Err(self.cleanup_error(transport, deadline, error).await);
        }
        let upload_id = self
            .upload_id
            .as_ref()
            .expect("multipart finish must have an upload id");
        let complete = match bounded_operation(
            transport.complete_multipart_if_absent(
                &self.physical_key,
                upload_id,
                &self.completed_parts,
            ),
            ArtifactObjectOperation::CompleteMultipart,
            deadline,
            cancellation,
        )
        .await
        {
            Ok(result) => result,
            Err(error) => Err(error),
        };
        match complete {
            Ok(()) => {
                self.upload_id = None;
                Ok(success_from_completion(self.logical_key, completion, false))
            }
            Err(original_error) => {
                if let Err(abort_error) = self.abort_active(transport, deadline).await {
                    return Err(ArtifactS3StreamWriteError::AbortFailed(abort_error));
                }
                if original_error.class == ArtifactRuntimeErrorClass::Conflict
                    || original_error.class == ArtifactRuntimeErrorClass::NotFound
                    || put_result_may_be_uncertain(original_error.class)
                {
                    let expected_size =
                        u64::try_from(completion.stored_size_bytes).map_err(|_| {
                            ArtifactS3StreamWriteError::Codec(ArtifactCodecError::SizeOverflow)
                        })?;
                    let reused = bounded_operation_without_cancellation(
                        verify_expected_existing(
                            transport,
                            &self.physical_key,
                            expected_size,
                            &completion.object_sha256,
                            original_error,
                        ),
                        ArtifactObjectOperation::Get,
                        deadline,
                    )
                    .await
                    .map_err(ArtifactS3StreamWriteError::Runtime)?
                    .map_err(ArtifactS3StreamWriteError::from_finite)?;
                    Ok(success_from_completion(
                        self.logical_key,
                        completion,
                        reused,
                    ))
                } else {
                    Err(ArtifactS3StreamWriteError::Runtime(original_error))
                }
            }
        }
    }

    pub(crate) async fn abort<T: ArtifactS3MultipartTransport>(
        mut self,
        transport: &T,
        deadline: Instant,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        self.terminal = true;
        self.codec.take();
        self.abort_active(transport, deadline)
            .await
            .map_err(ArtifactS3StreamWriteError::AbortFailed)
    }

    async fn upload_ready_codec_parts<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        loop {
            let ready = self.codec.as_mut().is_some_and(|codec| {
                codec.output_mut().len() >= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES
            });
            if !ready {
                return Ok(());
            }
            self.ensure_multipart(transport, deadline, cancellation)
                .await?;
            let part = self
                .codec
                .as_mut()
                .expect("active S3 stream must retain its codec")
                .output_mut()
                .take_prefix(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
            self.upload_one_part(transport, part, deadline, cancellation)
                .await?;
        }
    }

    async fn upload_ready_buffer_parts<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        buffer: &mut ArtifactS3PartBuffer,
        include_final: bool,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        while buffer.len() >= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES {
            self.ensure_multipart(transport, deadline, cancellation)
                .await?;
            let part = buffer.take_prefix(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
            self.upload_one_part(transport, part, deadline, cancellation)
                .await?;
        }
        if include_final && !buffer.is_empty() {
            self.ensure_multipart(transport, deadline, cancellation)
                .await?;
            let part = buffer.take_prefix(buffer.len());
            self.upload_one_part(transport, part, deadline, cancellation)
                .await?;
        }
        Ok(())
    }

    pub(super) async fn ensure_multipart<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        if self.upload_id.is_some() {
            return Ok(());
        }
        self.upload_id = Some(
            bounded_operation(
                transport.create_multipart(&self.physical_key),
                ArtifactObjectOperation::CreateMultipart,
                deadline,
                cancellation,
            )
            .await
            .map_err(ArtifactS3StreamWriteError::Runtime)??,
        );
        Ok(())
    }

    async fn upload_one_part<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        part: ArtifactS3BufferedPart,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        let part_number = i32::try_from(self.completed_parts.len() + 1)
            .ok()
            .filter(|number| *number <= ARTIFACT_S3_MAX_MULTIPART_PARTS)
            .ok_or_else(|| {
                ArtifactS3StreamWriteError::Runtime(protocol_runtime_error(
                    ArtifactObjectOperation::UploadPart,
                ))
            })?;
        let upload_id = self
            .upload_id
            .as_ref()
            .expect("upload part must follow multipart creation");
        let etag = bounded_operation(
            transport.upload_part(
                &self.physical_key,
                upload_id,
                part_number,
                part.bytes.clone(),
            ),
            ArtifactObjectOperation::UploadPart,
            deadline,
            cancellation,
        )
        .await
        .map_err(ArtifactS3StreamWriteError::Runtime)??;
        self.completed_parts
            .push(ArtifactS3CompletedPart::new(part_number, etag));
        Ok(())
    }

    async fn cleanup_error<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        deadline: Instant,
        original: ArtifactS3StreamWriteError,
    ) -> ArtifactS3StreamWriteError {
        match self.abort_active(transport, deadline).await {
            Ok(()) => original,
            Err(error) => ArtifactS3StreamWriteError::AbortFailed(error),
        }
    }

    async fn abort_active<T: ArtifactS3MultipartTransport>(
        &mut self,
        transport: &T,
        deadline: Instant,
    ) -> Result<(), ArtifactS3RuntimeError> {
        let Some(upload_id) = self.upload_id.as_ref() else {
            return Ok(());
        };
        let abort = bounded_operation_without_cancellation(
            transport.abort_multipart(&self.physical_key, upload_id),
            ArtifactObjectOperation::AbortMultipart,
            deadline,
        )
        .await?;
        if let Err(error) = abort
            && error.class != ArtifactRuntimeErrorClass::NotFound
        {
            return Err(error);
        }
        self.upload_id = None;
        self.completed_parts.clear();
        Ok(())
    }
}

impl fmt::Debug for ArtifactS3StreamWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3StreamWriter")
            .field("multipart_started", &self.upload_id.is_some())
            .field("completed_part_count", &self.completed_parts.len())
            .field("terminal", &self.terminal)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3StreamWriteError {
    #[error("Artifact S3 stream encoding failed")]
    Codec(#[source] ArtifactCodecError),
    #[error("Artifact S3 compressed-byte budget is exhausted")]
    CapacityExhausted,
    #[error("Artifact S3 stream operation failed")]
    Runtime(#[from] ArtifactS3RuntimeError),
    #[error("Artifact S3 stream abort was not confirmed")]
    AbortFailed(#[source] ArtifactS3RuntimeError),
    #[error("Artifact S3 stream is already terminal")]
    Terminal,
}

impl ArtifactS3StreamWriteError {
    fn from_finite(error: ArtifactS3FiniteWriteError) -> Self {
        match error {
            ArtifactS3FiniteWriteError::Codec(error) => Self::Codec(error),
            ArtifactS3FiniteWriteError::RequiresMultipart => {
                Self::Runtime(protocol_runtime_error(ArtifactObjectOperation::Put))
            }
            ArtifactS3FiniteWriteError::Runtime(error)
            | ArtifactS3FiniteWriteError::ObjectConflict(error) => Self::Runtime(error),
        }
    }
}

fn success_from_completion(
    logical_key: crate::domain::request_evidence::ArtifactObjectKeyV1,
    completion: ArtifactCodecCompletion,
    reused_existing: bool,
) -> ArtifactObjectWriteSuccess {
    ArtifactObjectWriteSuccess {
        stored_size_bytes: completion.stored_size_bytes,
        content_sha256: completion.content_sha256,
        object_sha256: completion.object_sha256,
        storage_backend: ArtifactStorageBackendV4::S3,
        object_key: logical_key,
        reused_existing,
    }
}

async fn bounded_operation<T, E, F>(
    future: F,
    operation: ArtifactObjectOperation,
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<Result<T, E>, ArtifactS3RuntimeError>
where
    F: Future<Output = Result<T, E>>,
{
    tokio::pin!(future);
    tokio::select! {
        biased;
        () = cancellation.cancelled() => Err(cancelled_runtime_error(operation)),
        () = tokio::time::sleep_until(deadline) => Err(timeout_runtime_error(operation)),
        result = &mut future => Ok(result),
    }
}

async fn bounded_operation_without_cancellation<T, E, F>(
    future: F,
    operation: ArtifactObjectOperation,
    deadline: Instant,
) -> Result<Result<T, E>, ArtifactS3RuntimeError>
where
    F: Future<Output = Result<T, E>>,
{
    tokio::time::timeout_at(deadline, future)
        .await
        .map_err(|_| timeout_runtime_error(operation))
}

fn timeout_runtime_error(operation: ArtifactObjectOperation) -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Timeout,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    )
}

pub(crate) fn cancelled_runtime_error(
    operation: ArtifactObjectOperation,
) -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Cancelled,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    )
}

fn protocol_runtime_error(operation: ArtifactObjectOperation) -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Protocol,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    )
}
