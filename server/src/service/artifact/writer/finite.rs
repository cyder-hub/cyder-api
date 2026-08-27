use std::sync::Arc;

use bytes::Bytes;
use rand::Rng;
use tokio_util::sync::CancellationToken;

#[cfg(test)]
use super::super::ArtifactS3FiniteWriteError;
use super::super::{
    ArtifactCodecError, ArtifactFailureCodeV4, ArtifactManifestMetadata, ArtifactObjectBackend,
    ArtifactObjectWriteError, ArtifactObjectWriteSuccess, ArtifactRuntimeErrorClass,
    ArtifactS3MemoryAccount, ArtifactS3StreamWriteError, ArtifactStagingNonceV1,
};
use super::state::ArtifactWriterShared;

pub(super) fn execute_blocking_write(
    backend: Arc<ArtifactObjectBackend>,
    shared: Arc<ArtifactWriterShared>,
    metadata: ArtifactManifestMetadata,
    body: Bytes,
    deadline: tokio::time::Instant,
    cancellation: CancellationToken,
) -> Result<ArtifactObjectWriteSuccess, ArtifactFailureCodeV4> {
    let capacity = backend.capacity().map_err(|_| {
        shared.mark_degraded();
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
        ArtifactObjectWriteError::Compression => ArtifactFailureCodeV4::CompressionFailed,
        ArtifactObjectWriteError::ObjectConflict => ArtifactFailureCodeV4::ObjectConflict,
        ArtifactObjectWriteError::ObjectFinalize(_) => ArtifactFailureCodeV4::ObjectFinalizeFailed,
        ArtifactObjectWriteError::ObjectWrite(_) => ArtifactFailureCodeV4::ObjectWriteFailed,
        ArtifactObjectWriteError::S3Stream(error) => map_s3_stream_write_error(shared, error),
        ArtifactObjectWriteError::BackendMismatch => ArtifactFailureCodeV4::WriterUnavailable,
    }
}

#[cfg(test)]
pub(super) fn map_s3_finite_write_error(
    shared: &ArtifactWriterShared,
    error: ArtifactS3FiniteWriteError,
) -> ArtifactFailureCodeV4 {
    match error {
        ArtifactS3FiniteWriteError::Codec(ArtifactCodecError::Compression) => {
            ArtifactFailureCodeV4::CompressionFailed
        }
        ArtifactS3FiniteWriteError::Codec(
            ArtifactCodecError::Write | ArtifactCodecError::SizeOverflow,
        )
        | ArtifactS3FiniteWriteError::RequiresMultipart => ArtifactFailureCodeV4::ObjectWriteFailed,
        ArtifactS3FiniteWriteError::Runtime(error) => {
            error.emit_log();
            shared.record_backend_error(error);
            ArtifactFailureCodeV4::ObjectWriteFailed
        }
        ArtifactS3FiniteWriteError::ObjectConflict(error) => {
            error.emit_log();
            shared.record_backend_error(error);
            ArtifactFailureCodeV4::ObjectConflict
        }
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
        ArtifactS3StreamWriteError::Runtime(error) => {
            error.emit_log();
            shared.record_backend_error(error);
            if error.class == ArtifactRuntimeErrorClass::Conflict {
                ArtifactFailureCodeV4::ObjectConflict
            } else {
                ArtifactFailureCodeV4::ObjectWriteFailed
            }
        }
        ArtifactS3StreamWriteError::AbortFailed(error) => {
            error.emit_log();
            shared.record_backend_error(error);
            ArtifactFailureCodeV4::ObjectFinalizeFailed
        }
        ArtifactS3StreamWriteError::Terminal => ArtifactFailureCodeV4::WriterUnavailable,
    }
}
