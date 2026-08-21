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

use super::{
    ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3FailureKind,
    ArtifactS3FailureObservation, ArtifactS3MultipartUploadId, ArtifactS3Namespace,
    ArtifactS3ObjectKey, ArtifactS3RuntimeError, ArtifactS3ServiceCode,
};
use crate::service::{
    artifact::{
        ArtifactCodecCompletion, ArtifactCodecError, ArtifactCodecWriter, ArtifactKindV4,
        ArtifactObjectWriteSuccess, ArtifactStorageBackendV4,
    },
    request_evidence::RequestRecordId,
};

pub(crate) const ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES: usize = 8 * 1024 * 1024;
const ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES: usize = 64 * 1024;
const ARTIFACT_S3_MAX_MULTIPART_PARTS: i32 = 10_000;

pub(crate) struct ArtifactS3PreparedObject {
    bytes: Bytes,
    completion: ArtifactCodecCompletion,
}

impl ArtifactS3PreparedObject {
    pub(crate) fn encode(body: &Bytes) -> Result<Self, ArtifactS3FiniteWriteError> {
        let mut codec = ArtifactCodecWriter::new(Vec::new());
        codec
            .append(body)
            .map_err(ArtifactS3FiniteWriteError::Codec)?;
        let (bytes, completion) = codec.finish().map_err(ArtifactS3FiniteWriteError::Codec)?;
        Ok(Self {
            bytes: Bytes::from(bytes),
            completion,
        })
    }

    pub(crate) fn is_small(&self) -> bool {
        self.bytes.len() < ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES
    }

    pub(crate) fn stored_size_bytes(&self) -> i64 {
        self.completion.stored_size_bytes
    }

    pub(crate) fn original_size_bytes(&self) -> i64 {
        self.completion.original_size_bytes
    }

    pub(crate) fn object_sha256(&self) -> &str {
        &self.completion.object_sha256
    }

    pub(crate) fn content_sha256(&self) -> &str {
        &self.completion.content_sha256
    }

    pub(super) fn bytes(&self) -> &Bytes {
        &self.bytes
    }
}

impl fmt::Debug for ArtifactS3PreparedObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3PreparedObject")
            .field("stored_size_bytes", &self.completion.stored_size_bytes)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ArtifactS3ExistingObject {
    Absent,
    Present {
        stored_size_bytes: u64,
        object_sha256: Option<String>,
    },
}

impl fmt::Debug for ArtifactS3ExistingObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent => formatter.write_str("ArtifactS3ExistingObject::Absent"),
            Self::Present {
                stored_size_bytes,
                object_sha256: _,
            } => formatter
                .debug_struct("ArtifactS3ExistingObject::Present")
                .field("stored_size_bytes", stored_size_bytes)
                .finish_non_exhaustive(),
        }
    }
}

#[async_trait]
pub(crate) trait ArtifactS3FiniteTransport: Send + Sync {
    async fn put_small_if_absent(
        &self,
        key: &ArtifactS3ObjectKey,
        body: Bytes,
    ) -> Result<(), ArtifactS3RuntimeError>;

    async fn get_existing_object(
        &self,
        key: &ArtifactS3ObjectKey,
        maximum_bytes: u64,
    ) -> Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError>;
}

pub(super) async fn write_finite<T: ArtifactS3FiniteTransport>(
    transport: &T,
    namespace: &ArtifactS3Namespace,
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV4,
    body: &Bytes,
) -> Result<ArtifactObjectWriteSuccess, ArtifactS3FiniteWriteError> {
    let prepared = ArtifactS3PreparedObject::encode(body)?;
    publish_prepared_small(transport, namespace, request_id, artifact_kind, prepared).await
}

pub(super) async fn publish_prepared_small<T: ArtifactS3FiniteTransport>(
    transport: &T,
    namespace: &ArtifactS3Namespace,
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV4,
    prepared: ArtifactS3PreparedObject,
) -> Result<ArtifactObjectWriteSuccess, ArtifactS3FiniteWriteError> {
    if !prepared.is_small() {
        return Err(ArtifactS3FiniteWriteError::RequiresMultipart);
    }
    let logical_key =
        crate::service::artifact::ArtifactObjectKeyV1::for_request(&request_id, artifact_kind);
    let physical_key = namespace.final_key(&logical_key);
    let put = transport
        .put_small_if_absent(&physical_key, prepared.bytes.clone())
        .await;
    let reused_existing = match put {
        Ok(()) => false,
        Err(error) if error.class == ArtifactRuntimeErrorClass::Conflict => {
            verify_existing(transport, &physical_key, &prepared, error).await?
        }
        Err(error) if put_result_may_be_uncertain(error.class) => {
            verify_existing(transport, &physical_key, &prepared, error).await?
        }
        Err(error) => return Err(ArtifactS3FiniteWriteError::Runtime(error)),
    };
    Ok(ArtifactObjectWriteSuccess {
        stored_size_bytes: prepared.completion.stored_size_bytes,
        content_sha256: prepared.completion.content_sha256,
        object_sha256: prepared.completion.object_sha256,
        storage_backend: ArtifactStorageBackendV4::S3,
        object_key: logical_key,
        reused_existing,
    })
}

async fn verify_existing<T: ArtifactS3FiniteTransport>(
    transport: &T,
    key: &ArtifactS3ObjectKey,
    prepared: &ArtifactS3PreparedObject,
    original_error: ArtifactS3RuntimeError,
) -> Result<bool, ArtifactS3FiniteWriteError> {
    let expected_size = u64::try_from(prepared.completion.stored_size_bytes)
        .map_err(|_| ArtifactS3FiniteWriteError::Codec(ArtifactCodecError::SizeOverflow))?;
    verify_expected_existing(
        transport,
        key,
        expected_size,
        &prepared.completion.object_sha256,
        original_error,
    )
    .await
}

async fn verify_expected_existing<T: ArtifactS3FiniteTransport>(
    transport: &T,
    key: &ArtifactS3ObjectKey,
    expected_size: u64,
    expected_object_sha256: &str,
    original_error: ArtifactS3RuntimeError,
) -> Result<bool, ArtifactS3FiniteWriteError> {
    match transport.get_existing_object(key, expected_size).await? {
        ArtifactS3ExistingObject::Absent => {
            Err(ArtifactS3FiniteWriteError::Runtime(original_error))
        }
        ArtifactS3ExistingObject::Present {
            stored_size_bytes,
            object_sha256: Some(object_sha256),
        } if stored_size_bytes == expected_size && object_sha256 == expected_object_sha256 => {
            Ok(true)
        }
        ArtifactS3ExistingObject::Present { .. } => Err(
            ArtifactS3FiniteWriteError::ObjectConflict(object_conflict_error()),
        ),
    }
}

fn put_result_may_be_uncertain(class: ArtifactRuntimeErrorClass) -> bool {
    matches!(
        class,
        ArtifactRuntimeErrorClass::Timeout
            | ArtifactRuntimeErrorClass::Throttled
            | ArtifactRuntimeErrorClass::Transport
            | ArtifactRuntimeErrorClass::Tls
            | ArtifactRuntimeErrorClass::ServiceUnavailable
            | ArtifactRuntimeErrorClass::Cancelled
            | ArtifactRuntimeErrorClass::Unknown
    )
}

fn object_conflict_error() -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        ArtifactObjectOperation::Put,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Service,
            http_status: Some(412),
            service_code: ArtifactS3ServiceCode::PreconditionFailed,
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3FiniteWriteError {
    #[error("Artifact S3 object encoding failed")]
    Codec(#[source] ArtifactCodecError),
    #[error("Artifact S3 object requires multipart publishing")]
    RequiresMultipart,
    #[error("Artifact S3 finite object operation failed")]
    Runtime(#[from] ArtifactS3RuntimeError),
    #[error("Artifact S3 object conflicts with an existing object")]
    ObjectConflict(#[source] ArtifactS3RuntimeError),
}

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

struct ArtifactS3PartBuffer {
    bytes: BytesMut,
    lease: ArtifactS3MemoryLease,
    capacity_exhausted: Arc<AtomicBool>,
}

impl ArtifactS3PartBuffer {
    fn new(account: Arc<dyn ArtifactS3MemoryAccount>, capacity_exhausted: Arc<AtomicBool>) -> Self {
        Self {
            bytes: BytesMut::new(),
            lease: ArtifactS3MemoryLease::empty(account),
            capacity_exhausted,
        }
    }

    fn len(&self) -> usize {
        self.bytes.len()
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    fn take_prefix(&mut self, bytes: usize) -> ArtifactS3BufferedPart {
        assert!(
            bytes <= self.bytes.len(),
            "Artifact S3 part buffer underflow"
        );
        ArtifactS3BufferedPart {
            bytes: self.bytes.split_to(bytes).freeze(),
            _lease: self.lease.split_to(bytes),
        }
    }

    fn take_all(&mut self) -> ArtifactS3BufferedPart {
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

struct ArtifactS3BufferedPart {
    bytes: Bytes,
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
    logical_key: crate::service::artifact::ArtifactObjectKeyV1,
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
        let logical_key =
            crate::service::artifact::ArtifactObjectKeyV1::for_request(&request_id, artifact_kind);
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

    async fn ensure_multipart<T: ArtifactS3MultipartTransport>(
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
    logical_key: crate::service::artifact::ArtifactObjectKeyV1,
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

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, future::pending, sync::Mutex, time::Duration};

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::service::artifact::{
        ArtifactCaptureRequestV4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
        ArtifactManifestMetadata, ArtifactObjectOperation, ArtifactS3FailureKind,
        ArtifactS3FailureObservation, ArtifactS3KeyPrefix, ArtifactS3ServiceCode, lower_digest,
    };

    struct FakeState {
        put: Option<Result<(), ArtifactS3RuntimeError>>,
        get: VecDeque<Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError>>,
        put_bodies: Vec<Bytes>,
        get_calls: usize,
    }

    impl Default for FakeState {
        fn default() -> Self {
            Self {
                put: Some(Ok(())),
                get: VecDeque::new(),
                put_bodies: Vec::new(),
                get_calls: 0,
            }
        }
    }

    #[derive(Default)]
    struct FakeTransport(Mutex<FakeState>);

    #[async_trait]
    impl ArtifactS3FiniteTransport for FakeTransport {
        async fn put_small_if_absent(
            &self,
            _key: &ArtifactS3ObjectKey,
            body: Bytes,
        ) -> Result<(), ArtifactS3RuntimeError> {
            let mut state = self.0.lock().unwrap();
            state.put_bodies.push(body);
            state.put.take().unwrap()
        }

        async fn get_existing_object(
            &self,
            _key: &ArtifactS3ObjectKey,
            _maximum_bytes: u64,
        ) -> Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError> {
            let mut state = self.0.lock().unwrap();
            state.get_calls += 1;
            state.get.pop_front().unwrap()
        }
    }

    #[derive(Default)]
    struct TestMemoryState {
        current: usize,
        high_water: usize,
    }

    struct TestMemoryAccount {
        maximum: usize,
        state: Mutex<TestMemoryState>,
    }

    impl TestMemoryAccount {
        fn new(maximum: usize) -> Self {
            Self {
                maximum,
                state: Mutex::new(TestMemoryState::default()),
            }
        }

        fn snapshot(&self) -> (usize, usize) {
            let state = self.state.lock().unwrap();
            (state.current, state.high_water)
        }
    }

    impl ArtifactS3MemoryAccount for TestMemoryAccount {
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

    struct MultipartState {
        fail_at: Option<ArtifactObjectOperation>,
        fail_class: ArtifactRuntimeErrorClass,
        hang_at: Option<ArtifactObjectOperation>,
        abort_error: Option<ArtifactS3RuntimeError>,
        existing: Option<Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError>>,
        calls: Vec<ArtifactObjectOperation>,
        put_bodies: Vec<Bytes>,
        uploaded_parts: Vec<(i32, Bytes)>,
        completed_parts: Vec<(i32, String)>,
    }

    impl Default for MultipartState {
        fn default() -> Self {
            Self {
                fail_at: None,
                fail_class: ArtifactRuntimeErrorClass::Transport,
                hang_at: None,
                abort_error: None,
                existing: Some(Ok(ArtifactS3ExistingObject::Absent)),
                calls: Vec::new(),
                put_bodies: Vec::new(),
                uploaded_parts: Vec::new(),
                completed_parts: Vec::new(),
            }
        }
    }

    #[derive(Default)]
    struct MultipartTransport(Mutex<MultipartState>);

    impl MultipartTransport {
        fn scripted(state: MultipartState) -> Self {
            Self(Mutex::new(state))
        }

        async fn before_operation(
            &self,
            operation: ArtifactObjectOperation,
        ) -> Result<(), ArtifactS3RuntimeError> {
            let (should_hang, failure_class) = {
                let mut state = self.0.lock().unwrap();
                state.calls.push(operation);
                (
                    state.hang_at == Some(operation),
                    (state.fail_at == Some(operation)).then_some(state.fail_class),
                )
            };
            if should_hang {
                pending::<()>().await;
            }
            if let Some(class) = failure_class {
                Err(runtime_operation_error(operation, class))
            } else {
                Ok(())
            }
        }
    }

    #[async_trait]
    impl ArtifactS3FiniteTransport for MultipartTransport {
        async fn put_small_if_absent(
            &self,
            _key: &ArtifactS3ObjectKey,
            body: Bytes,
        ) -> Result<(), ArtifactS3RuntimeError> {
            self.before_operation(ArtifactObjectOperation::Put).await?;
            self.0.lock().unwrap().put_bodies.push(body);
            Ok(())
        }

        async fn get_existing_object(
            &self,
            _key: &ArtifactS3ObjectKey,
            _maximum_bytes: u64,
        ) -> Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError> {
            self.before_operation(ArtifactObjectOperation::Get).await?;
            self.0.lock().unwrap().existing.take().unwrap()
        }
    }

    #[async_trait]
    impl ArtifactS3MultipartTransport for MultipartTransport {
        async fn create_multipart(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3RuntimeError> {
            self.before_operation(ArtifactObjectOperation::CreateMultipart)
                .await?;
            Ok(ArtifactS3MultipartUploadId::new("private-upload-id").unwrap())
        }

        async fn upload_part(
            &self,
            _key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
            part_number: i32,
            body: Bytes,
        ) -> Result<ArtifactS3PartEtag, ArtifactS3RuntimeError> {
            self.before_operation(ArtifactObjectOperation::UploadPart)
                .await?;
            self.0
                .lock()
                .unwrap()
                .uploaded_parts
                .push((part_number, body));
            ArtifactS3PartEtag::new(format!("private-etag-{part_number}"))
        }

        async fn complete_multipart_if_absent(
            &self,
            _key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
            parts: &[ArtifactS3CompletedPart],
        ) -> Result<(), ArtifactS3RuntimeError> {
            self.before_operation(ArtifactObjectOperation::CompleteMultipart)
                .await?;
            self.0.lock().unwrap().completed_parts = parts
                .iter()
                .map(|part| (part.part_number(), part.etag().to_string()))
                .collect();
            Ok(())
        }

        async fn abort_multipart(
            &self,
            _key: &ArtifactS3ObjectKey,
            _upload_id: &ArtifactS3MultipartUploadId,
        ) -> Result<(), ArtifactS3RuntimeError> {
            self.before_operation(ArtifactObjectOperation::AbortMultipart)
                .await?;
            let mut state = self.0.lock().unwrap();
            if let Some(error) = state.abort_error.take() {
                Err(error)
            } else {
                Ok(())
            }
        }
    }

    fn runtime_operation_error(
        operation: ArtifactObjectOperation,
        class: ArtifactRuntimeErrorClass,
    ) -> ArtifactS3RuntimeError {
        let (kind, status) = match class {
            ArtifactRuntimeErrorClass::Timeout => (ArtifactS3FailureKind::Timeout, None),
            ArtifactRuntimeErrorClass::Conflict => (ArtifactS3FailureKind::Service, Some(412)),
            ArtifactRuntimeErrorClass::NotFound => (ArtifactS3FailureKind::Service, Some(404)),
            ArtifactRuntimeErrorClass::ServiceUnavailable => {
                (ArtifactS3FailureKind::Service, Some(503))
            }
            _ => (ArtifactS3FailureKind::Transport, None),
        };
        ArtifactS3RuntimeError::classify(
            operation,
            1,
            ArtifactS3FailureObservation {
                kind,
                http_status: status,
                service_code: match class {
                    ArtifactRuntimeErrorClass::Conflict => {
                        ArtifactS3ServiceCode::PreconditionFailed
                    }
                    ArtifactRuntimeErrorClass::NotFound => ArtifactS3ServiceCode::NoSuchKey,
                    ArtifactRuntimeErrorClass::ServiceUnavailable => {
                        ArtifactS3ServiceCode::ServiceUnavailable
                    }
                    _ => ArtifactS3ServiceCode::Unknown,
                },
            },
        )
    }

    fn stream_writer(account: Arc<dyn ArtifactS3MemoryAccount>) -> ArtifactS3StreamWriter {
        ArtifactS3StreamWriter::new(
            &namespace(),
            request_id(),
            ArtifactKindV4::UpstreamResponse,
            account,
        )
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(30)
    }

    fn namespace() -> ArtifactS3Namespace {
        ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("owned").unwrap())
    }

    fn request_id() -> RequestRecordId {
        RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap()
    }

    fn runtime_error(class: ArtifactRuntimeErrorClass) -> ArtifactS3RuntimeError {
        let kind = match class {
            ArtifactRuntimeErrorClass::Timeout => ArtifactS3FailureKind::Timeout,
            ArtifactRuntimeErrorClass::Transport => ArtifactS3FailureKind::Transport,
            ArtifactRuntimeErrorClass::Tls => ArtifactS3FailureKind::Tls,
            ArtifactRuntimeErrorClass::Unknown => ArtifactS3FailureKind::Unknown,
            _ => ArtifactS3FailureKind::Service,
        };
        ArtifactS3RuntimeError::classify(
            ArtifactObjectOperation::Put,
            1,
            ArtifactS3FailureObservation {
                kind,
                http_status: match class {
                    ArtifactRuntimeErrorClass::Conflict => Some(412),
                    ArtifactRuntimeErrorClass::Authorization => Some(403),
                    ArtifactRuntimeErrorClass::Throttled => Some(429),
                    ArtifactRuntimeErrorClass::ServiceUnavailable => Some(503),
                    _ => None,
                },
                service_code: match class {
                    ArtifactRuntimeErrorClass::Conflict => {
                        ArtifactS3ServiceCode::PreconditionFailed
                    }
                    ArtifactRuntimeErrorClass::Authorization => ArtifactS3ServiceCode::AccessDenied,
                    ArtifactRuntimeErrorClass::Throttled => ArtifactS3ServiceCode::SlowDown,
                    ArtifactRuntimeErrorClass::ServiceUnavailable => {
                        ArtifactS3ServiceCode::ServiceUnavailable
                    }
                    _ => ArtifactS3ServiceCode::Unknown,
                },
            },
        )
    }

    fn observed(prepared: &ArtifactS3PreparedObject) -> ArtifactS3ExistingObject {
        ArtifactS3ExistingObject::Present {
            stored_size_bytes: prepared.stored_size_bytes() as u64,
            object_sha256: Some(prepared.object_sha256().to_string()),
        }
    }

    fn near_threshold_body() -> Bytes {
        incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES - 4096)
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
    async fn empty_one_byte_and_near_threshold_objects_use_exact_common_codec_and_s3_manifest_data()
    {
        let cases = [
            Bytes::new(),
            Bytes::from_static(b"x"),
            near_threshold_body(),
        ];
        for body in cases {
            let expected = ArtifactS3PreparedObject::encode(&body).unwrap();
            assert!(expected.is_small());
            if body.len() > 1 {
                assert!(
                    ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES - expected.bytes().len() < 4096,
                    "near-threshold fixture must exercise the small-object boundary"
                );
            }
            let transport = FakeTransport::default();
            let success = write_finite(
                &transport,
                &namespace(),
                request_id(),
                ArtifactKindV4::DownstreamRequest,
                &body,
            )
            .await
            .unwrap();
            let state = transport.0.lock().unwrap();
            let written = &state.put_bodies[0];
            assert_eq!(written, expected.bytes());
            assert_eq!(
                lower_digest(Sha256::digest(written)),
                expected.object_sha256()
            );
            assert_eq!(success.stored_size_bytes, expected.stored_size_bytes());
            assert_eq!(success.content_sha256, expected.content_sha256());
            assert_eq!(success.object_sha256, expected.object_sha256());
            assert_eq!(success.storage_backend, ArtifactStorageBackendV4::S3);
            assert!(!success.reused_existing);
            assert_eq!(state.get_calls, 0);
        }
    }

    #[tokio::test]
    async fn conflict_and_uncertain_put_reuse_only_a_full_equal_existing_object() {
        for class in [
            ArtifactRuntimeErrorClass::Conflict,
            ArtifactRuntimeErrorClass::Timeout,
            ArtifactRuntimeErrorClass::Throttled,
            ArtifactRuntimeErrorClass::Transport,
            ArtifactRuntimeErrorClass::Tls,
            ArtifactRuntimeErrorClass::ServiceUnavailable,
            ArtifactRuntimeErrorClass::Unknown,
        ] {
            let body = Bytes::from_static(b"same deterministic body");
            let prepared = ArtifactS3PreparedObject::encode(&body).unwrap();
            let transport = FakeTransport(Mutex::new(FakeState {
                put: Some(Err(runtime_error(class))),
                get: VecDeque::from([Ok(observed(&prepared))]),
                ..Default::default()
            }));
            let success = write_finite(
                &transport,
                &namespace(),
                request_id(),
                ArtifactKindV4::UpstreamRequest,
                &body,
            )
            .await
            .unwrap();
            assert!(success.reused_existing);
            assert_eq!(transport.0.lock().unwrap().get_calls, 1);
        }
    }

    #[tokio::test]
    async fn successful_s3_write_completes_the_backend_neutral_v4_manifest_contract() {
        let body = Bytes::from_static(b"manifest body");
        let request = ArtifactCaptureRequestV4::try_new(
            request_id().as_str(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactContentTypeV4::Json,
            ArtifactContentEncodingV4::Identity,
            body.clone(),
            1_724_000_000_000,
        )
        .unwrap();
        let parts = request.into_parts();
        let metadata = ArtifactManifestMetadata::from_parts(&parts);
        let success = write_finite(
            &FakeTransport::default(),
            &namespace(),
            parts.request_id,
            parts.artifact_kind,
            &body,
        )
        .await
        .unwrap();
        let manifest = metadata.complete_manifest(success);
        assert_eq!(
            manifest.storage_backend(),
            Some(ArtifactStorageBackendV4::S3)
        );
        assert!(
            manifest
                .object_key()
                .unwrap()
                .as_str()
                .starts_with("objects/v1/")
        );
        assert_eq!(manifest.original_size_bytes(), Some(body.len() as i64));
        assert!(manifest.stored_size_bytes().is_some());
        assert!(manifest.content_sha256().is_some());
        assert!(manifest.object_sha256().is_some());
    }

    #[tokio::test]
    async fn different_existing_object_is_conflict_and_never_overwritten() {
        let body = Bytes::from_static(b"new body");
        for existing in [
            ArtifactS3ExistingObject::Present {
                stored_size_bytes: 1,
                object_sha256: None,
            },
            ArtifactS3ExistingObject::Present {
                stored_size_bytes: ArtifactS3PreparedObject::encode(&body)
                    .unwrap()
                    .stored_size_bytes() as u64,
                object_sha256: Some("0".repeat(64)),
            },
        ] {
            let transport = FakeTransport(Mutex::new(FakeState {
                put: Some(Err(runtime_error(ArtifactRuntimeErrorClass::Conflict))),
                get: VecDeque::from([Ok(existing)]),
                ..Default::default()
            }));
            assert!(matches!(
                write_finite(
                    &transport,
                    &namespace(),
                    request_id(),
                    ArtifactKindV4::UpstreamResponse,
                    &body,
                )
                .await
                .unwrap_err(),
                ArtifactS3FiniteWriteError::ObjectConflict(error)
                    if error.class == ArtifactRuntimeErrorClass::Conflict
            ));
            assert_eq!(transport.0.lock().unwrap().put_bodies.len(), 1);
        }
    }

    #[tokio::test]
    async fn uncertain_absent_preserves_original_error_but_authorization_never_gets() {
        let body = Bytes::from_static(b"body");
        let transport = FakeTransport(Mutex::new(FakeState {
            put: Some(Err(runtime_error(ArtifactRuntimeErrorClass::Timeout))),
            get: VecDeque::from([Ok(ArtifactS3ExistingObject::Absent)]),
            ..Default::default()
        }));
        assert!(matches!(
            write_finite(
                &transport,
                &namespace(),
                request_id(),
                ArtifactKindV4::DownstreamResponse,
                &body,
            )
            .await
            .unwrap_err(),
            ArtifactS3FiniteWriteError::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Timeout
        ));
        assert_eq!(transport.0.lock().unwrap().get_calls, 1);

        let transport = FakeTransport(Mutex::new(FakeState {
            put: Some(Err(runtime_error(ArtifactRuntimeErrorClass::Authorization))),
            ..Default::default()
        }));
        assert!(matches!(
            write_finite(
                &transport,
                &namespace(),
                request_id(),
                ArtifactKindV4::DownstreamResponse,
                &body,
            )
            .await
            .unwrap_err(),
            ArtifactS3FiniteWriteError::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Authorization
        ));
        assert_eq!(transport.0.lock().unwrap().get_calls, 0);
    }

    #[tokio::test]
    async fn existing_object_verification_failure_preserves_the_get_error() {
        let body = Bytes::from_static(b"body");
        let get_error = ArtifactS3RuntimeError::classify(
            ArtifactObjectOperation::Get,
            1,
            ArtifactS3FailureObservation {
                kind: ArtifactS3FailureKind::Transport,
                http_status: None,
                service_code: ArtifactS3ServiceCode::Unknown,
            },
        );
        let transport = FakeTransport(Mutex::new(FakeState {
            put: Some(Err(runtime_error(ArtifactRuntimeErrorClass::Timeout))),
            get: VecDeque::from([Err(get_error)]),
            ..Default::default()
        }));
        assert!(matches!(
            write_finite(
                &transport,
                &namespace(),
                request_id(),
                ArtifactKindV4::DownstreamResponse,
                &body,
            )
            .await
            .unwrap_err(),
            ArtifactS3FiniteWriteError::Runtime(error)
                if error.operation == ArtifactObjectOperation::Get
                    && error.class == ArtifactRuntimeErrorClass::Transport
        ));
        assert_eq!(transport.0.lock().unwrap().get_calls, 1);
    }

    #[test]
    fn multipart_splitter_uses_exact_eight_mib_boundary_and_never_creates_empty_parts() {
        for (size, expected_full_parts, expected_remainder) in [
            (
                ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES - 1,
                0,
                ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES - 1,
            ),
            (ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES, 1, 0),
            (ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 1, 1, 1),
        ] {
            let account = Arc::new(TestMemoryAccount::new(size));
            let mut buffer =
                ArtifactS3PartBuffer::new(account.clone(), Arc::new(AtomicBool::new(false)));
            buffer.write_all(&vec![0_u8; size]).unwrap();
            let mut parts = Vec::new();
            while buffer.len() >= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES {
                parts.push(buffer.take_prefix(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES));
            }
            assert_eq!(parts.len(), expected_full_parts);
            assert!(parts.iter().all(|part| !part.bytes.is_empty()));
            assert_eq!(buffer.len(), expected_remainder);
            drop(parts);
            drop(buffer);
            assert_eq!(account.snapshot().0, 0);
        }
    }

    #[test]
    fn small_object_buffer_transfers_bytes_and_lease_without_copying() {
        let account = Arc::new(TestMemoryAccount::new(1024));
        let mut buffer =
            ArtifactS3PartBuffer::new(account.clone(), Arc::new(AtomicBool::new(false)));
        buffer.write_all(b"charged compressed bytes").unwrap();
        let original_pointer = buffer.bytes.as_ptr();
        let original_length = buffer.len();

        let part = buffer.take_all();
        assert!(buffer.is_empty());
        assert_eq!(part.bytes.as_ptr(), original_pointer);
        assert_eq!(part.bytes.len(), original_length);
        assert_eq!(account.snapshot().0, original_length);
        drop(buffer);
        assert_eq!(account.snapshot().0, original_length);
        drop(part);
        assert_eq!(account.snapshot().0, 0);
    }

    #[tokio::test]
    async fn stream_empty_and_one_byte_remain_finite_and_release_the_shared_budget() {
        for body in [Bytes::new(), Bytes::from_static(b"x")] {
            let account = Arc::new(TestMemoryAccount::new(1024 * 1024));
            let transport = MultipartTransport::default();
            let mut writer = stream_writer(account.clone());
            writer
                .append(&transport, &body, deadline(), &CancellationToken::new())
                .await
                .unwrap();
            let success = writer
                .finish(&transport, deadline(), &CancellationToken::new())
                .await
                .unwrap();
            assert_eq!(success.storage_backend, ArtifactStorageBackendV4::S3);
            let state = transport.0.lock().unwrap();
            assert_eq!(state.put_bodies.len(), 1);
            assert!(state.uploaded_parts.is_empty());
            assert!(
                !state
                    .calls
                    .contains(&ArtifactObjectOperation::CreateMultipart)
            );
            drop(state);
            assert_eq!(account.snapshot().0, 0);
        }
    }

    #[tokio::test]
    async fn multipart_stream_is_sequential_single_member_and_byte_identical_to_the_common_codec() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2 + 64 * 1024);
        let expected = ArtifactS3PreparedObject::encode(&body).unwrap();
        assert!(!expected.is_small());
        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2 + ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES,
        ));
        let transport = MultipartTransport::default();
        let mut writer = stream_writer(account.clone());
        for chunk in body.chunks(1024 * 1024) {
            writer
                .append(
                    &transport,
                    &Bytes::copy_from_slice(chunk),
                    deadline(),
                    &CancellationToken::new(),
                )
                .await
                .unwrap();
        }
        let success = writer
            .finish(&transport, deadline(), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(success.stored_size_bytes, expected.stored_size_bytes());
        assert_eq!(success.content_sha256, expected.content_sha256());
        assert_eq!(success.object_sha256, expected.object_sha256());

        let state = transport.0.lock().unwrap();
        assert!(state.put_bodies.is_empty());
        assert!(state.uploaded_parts.len() >= 3);
        for (index, (part_number, part)) in state.uploaded_parts.iter().enumerate() {
            assert_eq!(*part_number, (index + 1) as i32);
            if index + 1 != state.uploaded_parts.len() {
                assert_eq!(part.len(), ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
            } else {
                assert!(!part.is_empty());
                assert!(part.len() <= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
            }
        }
        let reassembled = state
            .uploaded_parts
            .iter()
            .flat_map(|(_, part)| part.iter().copied())
            .collect::<Vec<_>>();
        assert_eq!(reassembled, expected.bytes().as_ref());
        assert_eq!(state.completed_parts.len(), state.uploaded_parts.len());
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|operation| **operation == ArtifactObjectOperation::CreateMultipart)
                .count(),
            1
        );
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|operation| **operation == ArtifactObjectOperation::CompleteMultipart)
                .count(),
            1
        );
        drop(state);
        let (current, high_water) = account.snapshot();
        assert_eq!(current, 0);
        assert!(
            high_water
                <= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES
        );
    }

    #[tokio::test]
    async fn in_flight_part_and_unfilled_part_are_simultaneously_charged_to_one_budget() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
        ));
        let transport = Arc::new(MultipartTransport::scripted(MultipartState {
            hang_at: Some(ArtifactObjectOperation::UploadPart),
            ..Default::default()
        }));
        let cancellation = CancellationToken::new();
        let task_account = account.clone();
        let task_transport = transport.clone();
        let task_cancellation = cancellation.clone();
        let task = tokio::spawn(async move {
            let mut writer = stream_writer(task_account);
            let result = writer
                .append(&*task_transport, &body, deadline(), &task_cancellation)
                .await;
            (writer, result)
        });
        loop {
            if transport
                .0
                .lock()
                .unwrap()
                .calls
                .contains(&ArtifactObjectOperation::UploadPart)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        let (current, _) = account.snapshot();
        assert!(current > ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
        assert!(
            current
                <= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES * 2
        );
        cancellation.cancel();
        let (writer, result) = task.await.unwrap();
        assert!(matches!(
            result.unwrap_err(),
            ArtifactS3StreamWriteError::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Cancelled
        ));
        drop(writer);
        assert_eq!(account.snapshot().0, 0);
        assert_eq!(
            transport
                .0
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|value| **value == ArtifactObjectOperation::AbortMultipart)
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn create_upload_timeout_and_capacity_faults_abort_when_owned_and_release_memory() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        for (operation, expected_abort_calls) in [
            (ArtifactObjectOperation::CreateMultipart, 0),
            (ArtifactObjectOperation::UploadPart, 1),
        ] {
            let account = Arc::new(TestMemoryAccount::new(
                ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
            ));
            let transport = MultipartTransport::scripted(MultipartState {
                fail_at: Some(operation),
                fail_class: if operation == ArtifactObjectOperation::UploadPart {
                    ArtifactRuntimeErrorClass::Timeout
                } else {
                    ArtifactRuntimeErrorClass::Transport
                },
                ..Default::default()
            });
            let mut writer = stream_writer(account.clone());
            let error = writer
                .append(&transport, &body, deadline(), &CancellationToken::new())
                .await
                .unwrap_err();
            assert!(matches!(error, ArtifactS3StreamWriteError::Runtime(_)));
            drop(writer);
            let state = transport.0.lock().unwrap();
            assert_eq!(
                state
                    .calls
                    .iter()
                    .filter(|value| **value == ArtifactObjectOperation::AbortMultipart)
                    .count(),
                expected_abort_calls
            );
            drop(state);
            assert_eq!(account.snapshot().0, 0);
        }

        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES - 1,
        ));
        let transport = MultipartTransport::default();
        let mut writer = stream_writer(account.clone());
        assert_eq!(
            writer
                .append(&transport, &body, deadline(), &CancellationToken::new())
                .await
                .unwrap_err(),
            ArtifactS3StreamWriteError::CapacityExhausted
        );
        drop(writer);
        assert_eq!(account.snapshot().0, 0);
        assert!(transport.0.lock().unwrap().calls.is_empty());
    }

    #[tokio::test]
    async fn cancellation_after_create_aborts_once_and_abort_failure_is_not_hidden() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
        ));
        let transport = MultipartTransport::default();
        let mut writer = stream_writer(account.clone());
        writer
            .ensure_multipart(&transport, deadline(), &CancellationToken::new())
            .await
            .unwrap();
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let error = writer
            .append(&transport, &body, deadline(), &cancellation)
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            ArtifactS3StreamWriteError::Runtime(runtime)
                if runtime.class == ArtifactRuntimeErrorClass::Cancelled
        ));
        drop(writer);
        assert_eq!(
            transport
                .0
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|value| **value == ArtifactObjectOperation::AbortMultipart)
                .count(),
            1
        );
        assert_eq!(account.snapshot().0, 0);

        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
        ));
        let transport = MultipartTransport::scripted(MultipartState {
            fail_at: Some(ArtifactObjectOperation::UploadPart),
            abort_error: Some(runtime_operation_error(
                ArtifactObjectOperation::AbortMultipart,
                ArtifactRuntimeErrorClass::Transport,
            )),
            ..Default::default()
        });
        let mut writer = stream_writer(account.clone());
        assert!(matches!(
            writer
                .append(&transport, &body, deadline(), &CancellationToken::new())
                .await
                .unwrap_err(),
            ArtifactS3StreamWriteError::AbortFailed(error)
                if error.operation == ArtifactObjectOperation::AbortMultipart
        ));
        drop(writer);
        assert_eq!(account.snapshot().0, 0);
    }

    #[tokio::test]
    async fn conditional_complete_reuses_only_equal_existing_and_conflicts_on_different_bytes() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        let expected = ArtifactS3PreparedObject::encode(&body).unwrap();
        for (existing, expect_success) in [
            (observed(&expected), true),
            (
                ArtifactS3ExistingObject::Present {
                    stored_size_bytes: expected.stored_size_bytes() as u64,
                    object_sha256: Some("0".repeat(64)),
                },
                false,
            ),
        ] {
            let account = Arc::new(TestMemoryAccount::new(
                ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
            ));
            let transport = MultipartTransport::scripted(MultipartState {
                fail_at: Some(ArtifactObjectOperation::CompleteMultipart),
                fail_class: ArtifactRuntimeErrorClass::Conflict,
                existing: Some(Ok(existing)),
                ..Default::default()
            });
            let mut writer = stream_writer(account.clone());
            writer
                .append(&transport, &body, deadline(), &CancellationToken::new())
                .await
                .unwrap();
            let result = writer
                .finish(&transport, deadline(), &CancellationToken::new())
                .await;
            if expect_success {
                assert!(result.unwrap().reused_existing);
            } else {
                assert!(matches!(
                    result.unwrap_err(),
                    ArtifactS3StreamWriteError::Runtime(error)
                        if error.class == ArtifactRuntimeErrorClass::Conflict
                ));
            }
            let state = transport.0.lock().unwrap();
            assert_eq!(
                state
                    .calls
                    .iter()
                    .filter(|value| **value == ArtifactObjectOperation::AbortMultipart)
                    .count(),
                1
            );
            assert_eq!(
                state
                    .calls
                    .iter()
                    .filter(|value| **value == ArtifactObjectOperation::Get)
                    .count(),
                1
            );
            drop(state);
            assert_eq!(account.snapshot().0, 0);
        }
    }

    #[tokio::test]
    async fn uncertain_complete_absent_preserves_complete_error_after_confirmed_abort() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        for original_class in [
            ArtifactRuntimeErrorClass::ServiceUnavailable,
            ArtifactRuntimeErrorClass::NotFound,
        ] {
            let account = Arc::new(TestMemoryAccount::new(
                ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
            ));
            let transport = MultipartTransport::scripted(MultipartState {
                fail_at: Some(ArtifactObjectOperation::CompleteMultipart),
                fail_class: original_class,
                existing: Some(Ok(ArtifactS3ExistingObject::Absent)),
                ..Default::default()
            });
            let mut writer = stream_writer(account.clone());
            writer
                .append(&transport, &body, deadline(), &CancellationToken::new())
                .await
                .unwrap();
            assert!(matches!(
                writer
                    .finish(&transport, deadline(), &CancellationToken::new())
                    .await
                    .unwrap_err(),
                ArtifactS3StreamWriteError::Runtime(error)
                    if error.operation == ArtifactObjectOperation::CompleteMultipart
                        && error.class == original_class
            ));
            let state = transport.0.lock().unwrap();
            assert!(
                state
                    .calls
                    .contains(&ArtifactObjectOperation::AbortMultipart)
            );
            assert!(state.calls.contains(&ArtifactObjectOperation::Get));
            drop(state);
            assert_eq!(account.snapshot().0, 0);
        }
    }

    #[tokio::test]
    async fn complete_not_found_verifies_published_object_and_accepts_missing_upload_on_abort() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        let expected = ArtifactS3PreparedObject::encode(&body).unwrap();
        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
        ));
        let transport = MultipartTransport::scripted(MultipartState {
            fail_at: Some(ArtifactObjectOperation::CompleteMultipart),
            fail_class: ArtifactRuntimeErrorClass::NotFound,
            abort_error: Some(runtime_operation_error(
                ArtifactObjectOperation::AbortMultipart,
                ArtifactRuntimeErrorClass::NotFound,
            )),
            existing: Some(Ok(observed(&expected))),
            ..Default::default()
        });
        let mut writer = stream_writer(account.clone());
        writer
            .append(&transport, &body, deadline(), &CancellationToken::new())
            .await
            .unwrap();
        let success = writer
            .finish(&transport, deadline(), &CancellationToken::new())
            .await
            .unwrap();
        assert!(success.reused_existing);
        let state = transport.0.lock().unwrap();
        assert!(
            state
                .calls
                .contains(&ArtifactObjectOperation::AbortMultipart)
        );
        assert!(state.calls.contains(&ArtifactObjectOperation::Get));
        drop(state);
        assert_eq!(account.snapshot().0, 0);
    }

    #[tokio::test]
    async fn shutdown_cancellation_during_complete_aborts_and_verifies_before_terminal_failure() {
        let body = incompressible_body(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 64 * 1024);
        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
        ));
        let transport = Arc::new(MultipartTransport::scripted(MultipartState {
            hang_at: Some(ArtifactObjectOperation::CompleteMultipart),
            existing: Some(Ok(ArtifactS3ExistingObject::Absent)),
            ..Default::default()
        }));
        let mut writer = stream_writer(account.clone());
        writer
            .append(&*transport, &body, deadline(), &CancellationToken::new())
            .await
            .unwrap();
        let cancellation = CancellationToken::new();
        let task_transport = transport.clone();
        let task_cancellation = cancellation.clone();
        let task = tokio::spawn(async move {
            writer
                .finish(&*task_transport, deadline(), &task_cancellation)
                .await
        });
        loop {
            if transport
                .0
                .lock()
                .unwrap()
                .calls
                .contains(&ArtifactObjectOperation::CompleteMultipart)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        cancellation.cancel();
        assert!(matches!(
            task.await.unwrap().unwrap_err(),
            ArtifactS3StreamWriteError::Runtime(error)
                if error.operation == ArtifactObjectOperation::CompleteMultipart
                    && error.class == ArtifactRuntimeErrorClass::Cancelled
        ));
        let state = transport.0.lock().unwrap();
        assert!(
            state
                .calls
                .contains(&ArtifactObjectOperation::AbortMultipart)
        );
        assert!(state.calls.contains(&ArtifactObjectOperation::Get));
        drop(state);
        assert_eq!(account.snapshot().0, 0);
    }

    #[tokio::test]
    async fn explicit_abort_uses_remaining_deadline_and_releases_all_resources() {
        let account = Arc::new(TestMemoryAccount::new(
            ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES * 2,
        ));
        let transport = MultipartTransport::default();
        let mut writer = stream_writer(account.clone());
        writer
            .ensure_multipart(&transport, deadline(), &CancellationToken::new())
            .await
            .unwrap();
        writer.abort(&transport, deadline()).await.unwrap();
        let state = transport.0.lock().unwrap();
        assert_eq!(
            state
                .calls
                .iter()
                .filter(|value| **value == ArtifactObjectOperation::AbortMultipart)
                .count(),
            1
        );
        drop(state);
        assert_eq!(account.snapshot().0, 0);
    }

    #[test]
    fn exact_threshold_is_reserved_for_multipart_and_debug_is_hash_body_and_locator_free() {
        let prepared = ArtifactS3PreparedObject {
            bytes: Bytes::from(vec![0; ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES]),
            completion: ArtifactCodecCompletion {
                original_size_bytes: 1,
                stored_size_bytes: ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES as i64,
                content_sha256: "a".repeat(64),
                object_sha256: "b".repeat(64),
            },
        };
        assert!(!prepared.is_small());
        let rendered = format!(
            "{prepared:?} {:?} {:?} {:?} {:?}",
            ArtifactS3FiniteWriteError::ObjectConflict(object_conflict_error()),
            stream_writer(Arc::new(TestMemoryAccount::new(1024))),
            ArtifactS3MultipartUploadId::new("private-upload-id").unwrap(),
            ArtifactS3CompletedPart::new(1, ArtifactS3PartEtag::new("private-etag").unwrap(),),
        );
        for forbidden in [
            "aaaa",
            "bbbb",
            "objects/v1",
            "secret-bucket",
            "secret/prefix",
            "private-upload-id",
            "private-etag",
        ] {
            assert!(!rendered.contains(forbidden));
        }
    }
}
