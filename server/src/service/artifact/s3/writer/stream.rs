use std::{
    fmt,
    io::{self, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use bytes::{Bytes, BytesMut};
use cyder_object_store::{
    CompletedPart, MultipartUpload, ObjectStoreError, ObjectStoreErrorKind, ObjectWriteOutcome,
};
use thiserror::Error;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES, ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES};
use crate::service::artifact::{
    ArtifactCodecCompletion, ArtifactCodecError, ArtifactCodecWriter, ArtifactHashingReader,
    ArtifactObjectStoreSpec, ArtifactObjectWriteSuccess, ArtifactStorageBackendV4,
    ArtifactTransportStore,
};

const ARTIFACT_S3_MAX_MULTIPART_PARTS: u16 = 10_000;
const READ_BUFFER_BYTES: usize = 64 * 1024;

/// Shared compressed-byte budget used by every active S3 stream session.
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

    fn take_capacity_error(&self) -> bool {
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

pub(crate) struct ArtifactS3StreamWriter {
    spec: ArtifactObjectStoreSpec,
    codec: Option<ArtifactCodecWriter<ArtifactS3PartBuffer>>,
    capacity_exhausted: Arc<AtomicBool>,
    upload: Option<MultipartUpload>,
    completed_parts: Vec<CompletedPart>,
    terminal: bool,
}

impl ArtifactS3StreamWriter {
    pub(crate) fn new(
        spec: ArtifactObjectStoreSpec,
        memory_account: Arc<dyn ArtifactS3MemoryAccount>,
    ) -> Self {
        let capacity_exhausted = Arc::new(AtomicBool::new(false));
        Self {
            spec,
            codec: Some(ArtifactCodecWriter::new(ArtifactS3PartBuffer::new(
                memory_account,
                Arc::clone(&capacity_exhausted),
            ))),
            capacity_exhausted,
            upload: None,
            completed_parts: Vec::new(),
            terminal: false,
        }
    }

    pub(crate) fn original_size_bytes(&self) -> i64 {
        self.codec
            .as_ref()
            .map_or(0, ArtifactCodecWriter::original_size_bytes)
    }

    pub(crate) fn append(
        &mut self,
        store: &ArtifactTransportStore,
        bytes: &Bytes,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        self.ensure_active(deadline, cancellation)?;
        if self.terminal {
            return Err(ArtifactS3StreamWriteError::Terminal);
        }
        let result = self.append_inner(store, bytes, deadline, cancellation);
        if let Err(error) = result {
            self.terminal = true;
            return Err(self.cleanup_error(store, deadline, error));
        }
        Ok(())
    }

    fn append_inner(
        &mut self,
        store: &ArtifactTransportStore,
        bytes: &Bytes,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        for slice in bytes.chunks(ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES) {
            self.ensure_active(deadline, cancellation)?;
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
            self.upload_ready_codec_parts(store, deadline, cancellation)?;
        }
        Ok(())
    }

    pub(crate) fn finish(
        mut self,
        store: &ArtifactTransportStore,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactObjectWriteSuccess, ArtifactS3StreamWriteError> {
        self.ensure_active(deadline, cancellation)?;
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
                return Err(self.cleanup_error(store, deadline, error));
            }
        };

        if self.upload.is_none() && buffer.len() < ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES {
            let part = buffer.take_all();
            return publish_small(
                store,
                &self.spec,
                part.bytes,
                completion,
                deadline,
                cancellation,
            );
        }

        if let Err(error) =
            self.upload_ready_buffer_parts(store, &mut buffer, true, deadline, cancellation)
        {
            return Err(self.cleanup_error(store, deadline, error));
        }
        let upload = self
            .upload
            .as_ref()
            .expect("multipart finish must retain an upload handle");
        let completed = store.complete_multipart_blocking(upload, self.completed_parts.clone());
        self.ensure_active(deadline, cancellation)
            .map_err(|error| self.cleanup_error(store, deadline, error))?;
        match completed {
            Ok(outcome) => {
                validate_published_size(&outcome, &completion)?;
                self.upload = None;
                Ok(success_from_completion(&self.spec, completion, false))
            }
            Err(original_error) => {
                self.abort_active(store, deadline)
                    .map_err(ArtifactS3StreamWriteError::AbortFailed)?;
                if should_verify_existing(&original_error) {
                    verify_expected_existing(store, &self.spec, &completion, original_error)?;
                    Ok(success_from_completion(&self.spec, completion, true))
                } else {
                    Err(ArtifactS3StreamWriteError::Store(original_error))
                }
            }
        }
    }

    pub(crate) fn abort(
        mut self,
        store: &ArtifactTransportStore,
        deadline: Instant,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        self.terminal = true;
        self.codec.take();
        self.abort_active(store, deadline)
            .map_err(ArtifactS3StreamWriteError::AbortFailed)
    }

    fn upload_ready_codec_parts(
        &mut self,
        store: &ArtifactTransportStore,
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
            self.ensure_multipart(store, deadline, cancellation)?;
            let part = self
                .codec
                .as_mut()
                .expect("active S3 stream must retain its codec")
                .output_mut()
                .take_prefix(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
            self.upload_one_part(store, part, deadline, cancellation)?;
        }
    }

    fn upload_ready_buffer_parts(
        &mut self,
        store: &ArtifactTransportStore,
        buffer: &mut ArtifactS3PartBuffer,
        include_final: bool,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        while buffer.len() >= ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES {
            self.ensure_multipart(store, deadline, cancellation)?;
            let part = buffer.take_prefix(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES);
            self.upload_one_part(store, part, deadline, cancellation)?;
        }
        if include_final && !buffer.is_empty() {
            self.ensure_multipart(store, deadline, cancellation)?;
            let part = buffer.take_all();
            self.upload_one_part(store, part, deadline, cancellation)?;
        }
        Ok(())
    }

    fn ensure_multipart(
        &mut self,
        store: &ArtifactTransportStore,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        if self.upload.is_some() {
            return Ok(());
        }
        self.ensure_active(deadline, cancellation)?;
        self.upload = Some(
            store
                .create_multipart_blocking(self.spec.write_spec().clone())
                .map_err(ArtifactS3StreamWriteError::Store)?,
        );
        self.ensure_active(deadline, cancellation)
    }

    fn upload_one_part(
        &mut self,
        store: &ArtifactTransportStore,
        part: ArtifactS3BufferedPart,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        self.ensure_active(deadline, cancellation)?;
        let part_number = u16::try_from(self.completed_parts.len() + 1)
            .ok()
            .filter(|number| *number <= ARTIFACT_S3_MAX_MULTIPART_PARTS)
            .ok_or(ArtifactS3StreamWriteError::MultipartLimit)?;
        let upload = self
            .upload
            .as_ref()
            .expect("upload part must follow multipart creation");
        let uploaded = store
            .upload_part_blocking(upload, part_number, part.bytes)
            .map_err(ArtifactS3StreamWriteError::Store)?;
        self.ensure_active(deadline, cancellation)?;
        self.completed_parts.push(CompletedPart {
            part_number: uploaded.part_number,
            size_bytes: uploaded.size_bytes,
            entity_tag: uploaded.entity_tag,
        });
        Ok(())
    }

    fn cleanup_error(
        &mut self,
        store: &ArtifactTransportStore,
        deadline: Instant,
        original: ArtifactS3StreamWriteError,
    ) -> ArtifactS3StreamWriteError {
        match self.abort_active(store, deadline) {
            Ok(()) => original,
            Err(error) => ArtifactS3StreamWriteError::AbortFailed(error),
        }
    }

    fn abort_active(
        &mut self,
        store: &ArtifactTransportStore,
        deadline: Instant,
    ) -> Result<(), ObjectStoreError> {
        let Some(upload) = self.upload.take() else {
            return Ok(());
        };
        if Instant::now() >= deadline {
            self.upload = Some(upload);
            return Err(deadline_store_error());
        }
        match store.abort_multipart_blocking(upload.clone()) {
            Ok(()) => {
                self.completed_parts.clear();
                Ok(())
            }
            Err(error) if error.kind() == ObjectStoreErrorKind::NotFound => {
                self.completed_parts.clear();
                Ok(())
            }
            Err(error) => {
                self.upload = Some(upload);
                Err(error)
            }
        }
    }

    fn ensure_active(
        &self,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactS3StreamWriteError> {
        if cancellation.is_cancelled() {
            Err(ArtifactS3StreamWriteError::Cancelled)
        } else if Instant::now() >= deadline {
            Err(ArtifactS3StreamWriteError::DeadlineExceeded)
        } else {
            Ok(())
        }
    }
}

impl fmt::Debug for ArtifactS3StreamWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3StreamWriter")
            .field("multipart_started", &self.upload.is_some())
            .field("completed_part_count", &self.completed_parts.len())
            .field("terminal", &self.terminal)
            .finish_non_exhaustive()
    }
}

fn publish_small(
    store: &ArtifactTransportStore,
    spec: &ArtifactObjectStoreSpec,
    bytes: Bytes,
    completion: ArtifactCodecCompletion,
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<ArtifactObjectWriteSuccess, ArtifactS3StreamWriteError> {
    ensure_operation_active(deadline, cancellation)?;
    let mut writer = store
        .begin_write_blocking(spec.write_spec().clone())
        .map_err(ArtifactS3StreamWriteError::Store)?;
    if let Err(error) = store.append_write_blocking(&mut writer, &bytes) {
        return match store.abort_write_blocking(writer) {
            Ok(()) => Err(ArtifactS3StreamWriteError::Store(error)),
            Err(abort) => Err(ArtifactS3StreamWriteError::AbortFailed(abort)),
        };
    }
    let outcome = store.finish_write_blocking(writer);
    ensure_operation_active(deadline, cancellation)?;
    match outcome {
        Ok(outcome) => {
            validate_published_size(&outcome, &completion)?;
            Ok(success_from_completion(spec, completion, false))
        }
        Err(original_error) if should_verify_existing(&original_error) => {
            verify_expected_existing(store, spec, &completion, original_error)?;
            Ok(success_from_completion(spec, completion, true))
        }
        Err(error) => Err(ArtifactS3StreamWriteError::Store(error)),
    }
}

fn verify_expected_existing(
    store: &ArtifactTransportStore,
    spec: &ArtifactObjectStoreSpec,
    completion: &ArtifactCodecCompletion,
    original_error: ObjectStoreError,
) -> Result<(), ArtifactS3StreamWriteError> {
    let expected_size = u64::try_from(completion.stored_size_bytes)
        .map_err(|_| ArtifactS3StreamWriteError::Codec(ArtifactCodecError::SizeOverflow))?;
    let metadata = match store.head_blocking(spec.object_key()) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ObjectStoreErrorKind::NotFound => {
            return Err(ArtifactS3StreamWriteError::Store(original_error));
        }
        Err(error) => return Err(ArtifactS3StreamWriteError::Store(error)),
    };
    if metadata.size_bytes != expected_size {
        return Err(ArtifactS3StreamWriteError::ObjectConflict(original_error));
    }
    let reader = store
        .open_reader_blocking(spec.object_key())
        .map_err(ArtifactS3StreamWriteError::Store)?;
    let mut reader = ArtifactHashingReader::new(reader);
    let mut buffer = [0_u8; READ_BUFFER_BYTES];
    loop {
        let count = reader.read(&mut buffer).map_err(|error| {
            error
                .get_ref()
                .and_then(|source| source.downcast_ref::<ObjectStoreError>())
                .copied()
                .map_or(
                    ArtifactS3StreamWriteError::ExistingRead,
                    ArtifactS3StreamWriteError::Store,
                )
        })?;
        if count == 0 {
            break;
        }
    }
    let (observed_size, object_sha256) = reader.finish();
    if observed_size != expected_size || object_sha256 != completion.object_sha256 {
        return Err(ArtifactS3StreamWriteError::ObjectConflict(original_error));
    }
    Ok(())
}

fn should_verify_existing(error: &ObjectStoreError) -> bool {
    matches!(
        error.kind(),
        ObjectStoreErrorKind::AlreadyExists
            | ObjectStoreErrorKind::NotFound
            | ObjectStoreErrorKind::Cancelled
            | ObjectStoreErrorKind::Timeout
            | ObjectStoreErrorKind::Throttled
            | ObjectStoreErrorKind::Transport
            | ObjectStoreErrorKind::Tls
            | ObjectStoreErrorKind::ServiceUnavailable
            | ObjectStoreErrorKind::Unknown
    )
}

fn validate_published_size(
    outcome: &ObjectWriteOutcome,
    completion: &ArtifactCodecCompletion,
) -> Result<(), ArtifactS3StreamWriteError> {
    if outcome.metadata.size_bytes
        == u64::try_from(completion.stored_size_bytes).unwrap_or(u64::MAX)
    {
        Ok(())
    } else {
        Err(ArtifactS3StreamWriteError::PublishedSizeMismatch)
    }
}

fn success_from_completion(
    spec: &ArtifactObjectStoreSpec,
    completion: ArtifactCodecCompletion,
    reused_existing: bool,
) -> ArtifactObjectWriteSuccess {
    ArtifactObjectWriteSuccess {
        stored_size_bytes: completion.stored_size_bytes,
        content_sha256: completion.content_sha256,
        object_sha256: completion.object_sha256,
        storage_backend: ArtifactStorageBackendV4::S3,
        object_key: spec.artifact_key().clone(),
        reused_existing,
    }
}

fn ensure_operation_active(
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<(), ArtifactS3StreamWriteError> {
    if cancellation.is_cancelled() {
        Err(ArtifactS3StreamWriteError::Cancelled)
    } else if Instant::now() >= deadline {
        Err(ArtifactS3StreamWriteError::DeadlineExceeded)
    } else {
        Ok(())
    }
}

fn deadline_store_error() -> ObjectStoreError {
    ObjectStoreError::new(
        cyder_object_store::BackendKind::S3,
        cyder_object_store::ObjectStoreOperation::AbortMultipart,
        ObjectStoreErrorKind::Timeout,
    )
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactS3StreamWriteError {
    #[error("Artifact S3 object encoding failed")]
    Codec(#[source] ArtifactCodecError),
    #[error("Artifact S3 compressed-byte capacity is exhausted")]
    CapacityExhausted,
    #[error("Artifact S3 object transport operation failed")]
    Store(#[source] ObjectStoreError),
    #[error("Artifact S3 existing object conflicts with encoded bytes")]
    ObjectConflict(#[source] ObjectStoreError),
    #[error("Artifact S3 existing object read failed")]
    ExistingRead,
    #[error("Artifact S3 published size differs from encoded bytes")]
    PublishedSizeMismatch,
    #[error("Artifact S3 multipart abort failed")]
    AbortFailed(#[source] ObjectStoreError),
    #[error("Artifact S3 multipart part limit was exceeded")]
    MultipartLimit,
    #[error("Artifact S3 operation deadline elapsed")]
    DeadlineExceeded,
    #[error("Artifact S3 operation was cancelled")]
    Cancelled,
    #[error("Artifact S3 writer is terminal")]
    Terminal,
}
