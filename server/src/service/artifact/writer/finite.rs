use std::sync::Arc;

use bytes::Bytes;
use rand::Rng;
use tokio_util::sync::CancellationToken;

use super::super::{
    ArtifactCodecError, ArtifactFailureCode, ArtifactManifestMetadata, ArtifactObjectBackend,
    ArtifactObjectWriteError, ArtifactObjectWriteSuccess, ArtifactRuntimeErrorClass,
    ArtifactS3MemoryAccount, ArtifactS3StreamWriteError, ArtifactStagingNonce,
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
) -> Result<ArtifactObjectWriteSuccess, ArtifactFailureCode> {
    let capacity = backend.capacity().map_err(|error| {
        let super::super::ArtifactObjectCapacityError::Transport(error) = error;
        record_object_store_error(&shared, error);
        ArtifactFailureCode::WriterUnavailable
    })?;
    shared.validate_worker_probe(capacity)?;
    let nonce = ArtifactStagingNonce::from_bytes(rand::rng().random());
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
) -> ArtifactFailureCode {
    match error {
        ArtifactObjectWriteError::KeyMapping(_) => ArtifactFailureCode::WriterUnavailable,
        ArtifactObjectWriteError::Compression => ArtifactFailureCode::CompressionFailed,
        ArtifactObjectWriteError::ObjectConflict => ArtifactFailureCode::ObjectConflict,
        ArtifactObjectWriteError::ObjectFinalize(error) => {
            if let Some(error) = error.object_store_error() {
                record_object_store_error(shared, error);
            }
            ArtifactFailureCode::ObjectFinalizeFailed
        }
        ArtifactObjectWriteError::ObjectWrite(error) => {
            if let Some(error) = error.object_store_error() {
                record_object_store_error(shared, error);
            }
            ArtifactFailureCode::ObjectWriteFailed
        }
        ArtifactObjectWriteError::S3Stream(error) => map_s3_stream_write_error(shared, error),
        ArtifactObjectWriteError::BackendMismatch => ArtifactFailureCode::WriterUnavailable,
    }
}

pub(super) fn map_s3_stream_write_error(
    shared: &ArtifactWriterShared,
    error: ArtifactS3StreamWriteError,
) -> ArtifactFailureCode {
    match error {
        ArtifactS3StreamWriteError::Codec(ArtifactCodecError::Compression) => {
            ArtifactFailureCode::CompressionFailed
        }
        ArtifactS3StreamWriteError::Codec(
            ArtifactCodecError::Write | ArtifactCodecError::SizeOverflow,
        ) => ArtifactFailureCode::ObjectWriteFailed,
        ArtifactS3StreamWriteError::CapacityExhausted => ArtifactFailureCode::ByteCapacityExhausted,
        ArtifactS3StreamWriteError::Store(error) => {
            let class = record_object_store_error(shared, error);
            if class == ArtifactRuntimeErrorClass::Conflict {
                ArtifactFailureCode::ObjectConflict
            } else {
                ArtifactFailureCode::ObjectWriteFailed
            }
        }
        ArtifactS3StreamWriteError::AbortFailed(error) => {
            record_object_store_error(shared, error);
            ArtifactFailureCode::ObjectFinalizeFailed
        }
        ArtifactS3StreamWriteError::ObjectConflict(error) => {
            record_object_store_error(shared, error);
            ArtifactFailureCode::ObjectConflict
        }
        ArtifactS3StreamWriteError::ExistingRead
        | ArtifactS3StreamWriteError::PublishedSizeMismatch
        | ArtifactS3StreamWriteError::MultipartLimit => ArtifactFailureCode::ObjectFinalizeFailed,
        ArtifactS3StreamWriteError::DeadlineExceeded => ArtifactFailureCode::ObjectWriteFailed,
        ArtifactS3StreamWriteError::Cancelled => ArtifactFailureCode::ShutdownInterrupted,
        ArtifactS3StreamWriteError::Terminal => ArtifactFailureCode::WriterUnavailable,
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
