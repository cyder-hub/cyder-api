use std::sync::Arc;

use bytes::Bytes;
use rand::Rng;
use tokio_util::sync::CancellationToken;

use super::super::{
    ArtifactCodecError, ArtifactFailureCodeV4, ArtifactManifestMetadata, ArtifactObjectBackend,
    ArtifactObjectWriteError, ArtifactObjectWriteSuccess, ArtifactRuntimeErrorClass,
    ArtifactS3MemoryAccount, ArtifactS3StreamWriteError, ArtifactStagingNonceV1,
    classify_object_store_error, log_object_store_error,
};
use super::state::ArtifactWriterShared;
use cyder_object_store::ObjectStoreError;

pub(super) fn execute_blocking_write(
    backend: Arc<ArtifactObjectBackend>,
    shared: Arc<ArtifactWriterShared>,
    metadata: ArtifactManifestMetadata,
    body: Bytes,
    deadline: tokio::time::Instant,
    cancellation: CancellationToken,
) -> Result<ArtifactObjectWriteSuccess, ArtifactFailureCodeV4> {
    let capacity = backend.capacity().map_err(|error| {
        let super::super::ArtifactObjectCapacityError::Transport(error) = error;
        record_object_store_error(&shared, error);
        ArtifactFailureCodeV4::WriterUnavailable
    })?;
    shared.validate_worker_probe(capacity)?;
    let nonce = ArtifactStagingNonceV1::from_bytes(rand::rng().random());
    backend
        .write(
            metadata.request_id,
            metadata.artifact_kind,
            &body,
            nonce,
            Arc::clone(&shared) as Arc<dyn ArtifactS3MemoryAccount>,
            deadline,
            &cancellation,
        )
        .map_err(|error| map_backend_write_error(&shared, error))
}

pub(super) fn map_backend_write_error(
    shared: &ArtifactWriterShared,
    error: ArtifactObjectWriteError,
) -> ArtifactFailureCodeV4 {
    match error {
        ArtifactObjectWriteError::KeyMapping(_) => ArtifactFailureCodeV4::WriterUnavailable,
        ArtifactObjectWriteError::Compression => ArtifactFailureCodeV4::CompressionFailed,
        ArtifactObjectWriteError::ObjectConflict => ArtifactFailureCodeV4::ObjectConflict,
        ArtifactObjectWriteError::ObjectFinalize(error) => {
            if let Some(error) = error.object_store_error() {
                record_object_store_error(shared, error);
            }
            ArtifactFailureCodeV4::ObjectFinalizeFailed
        }
        ArtifactObjectWriteError::ObjectWrite(error) => {
            if let Some(error) = error.object_store_error() {
                record_object_store_error(shared, error);
            }
            ArtifactFailureCodeV4::ObjectWriteFailed
        }
        ArtifactObjectWriteError::S3Stream(error) => map_s3_stream_write_error(shared, error),
        ArtifactObjectWriteError::BackendMismatch => ArtifactFailureCodeV4::WriterUnavailable,
    }
}

pub(super) fn map_s3_stream_write_error(
    shared: &ArtifactWriterShared,
    error: ArtifactS3StreamWriteError,
) -> ArtifactFailureCodeV4 {
    match error {
        ArtifactS3StreamWriteError::Codec(ArtifactCodecError::Compression) => {
            ArtifactFailureCodeV4::CompressionFailed
        }
        ArtifactS3StreamWriteError::Codec(
            ArtifactCodecError::Write | ArtifactCodecError::SizeOverflow,
        ) => ArtifactFailureCodeV4::ObjectWriteFailed,
        ArtifactS3StreamWriteError::CapacityExhausted => {
            ArtifactFailureCodeV4::ByteCapacityExhausted
        }
        ArtifactS3StreamWriteError::Store(error) => {
            let class = record_object_store_error(shared, error);
            if class == ArtifactRuntimeErrorClass::Conflict {
                ArtifactFailureCodeV4::ObjectConflict
            } else {
                ArtifactFailureCodeV4::ObjectWriteFailed
            }
        }
        ArtifactS3StreamWriteError::AbortFailed(error) => {
            record_object_store_error(shared, error);
            ArtifactFailureCodeV4::ObjectFinalizeFailed
        }
        ArtifactS3StreamWriteError::ObjectConflict(error) => {
            record_object_store_error(shared, error);
            ArtifactFailureCodeV4::ObjectConflict
        }
        ArtifactS3StreamWriteError::ExistingRead
        | ArtifactS3StreamWriteError::PublishedSizeMismatch
        | ArtifactS3StreamWriteError::MultipartLimit => ArtifactFailureCodeV4::ObjectFinalizeFailed,
        ArtifactS3StreamWriteError::DeadlineExceeded => ArtifactFailureCodeV4::ObjectWriteFailed,
        ArtifactS3StreamWriteError::Cancelled => ArtifactFailureCodeV4::ShutdownInterrupted,
        ArtifactS3StreamWriteError::Terminal => ArtifactFailureCodeV4::WriterUnavailable,
    }
}

fn record_object_store_error(
    shared: &ArtifactWriterShared,
    error: ObjectStoreError,
) -> ArtifactRuntimeErrorClass {
    let class = classify_object_store_error(&error);
    log_object_store_error(error);
    shared.record_backend_error(class);
    class
}
