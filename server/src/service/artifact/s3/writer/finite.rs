use std::fmt;

use async_trait::async_trait;
use bytes::Bytes;
use thiserror::Error;

use super::super::{
    ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3FailureKind,
    ArtifactS3FailureObservation, ArtifactS3Namespace, ArtifactS3ObjectKey, ArtifactS3RuntimeError,
    ArtifactS3ServiceCode,
};
use super::ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES;
use crate::domain::request_evidence::RequestRecordId;
#[cfg(test)]
use crate::service::artifact::ArtifactCodecWriter;
use crate::service::artifact::{
    ArtifactCodecCompletion, ArtifactCodecError, ArtifactKindV4, ArtifactObjectWriteSuccess,
    ArtifactStorageBackendV4,
};

pub(crate) struct ArtifactS3PreparedObject {
    pub(super) bytes: Bytes,
    pub(super) completion: ArtifactCodecCompletion,
}

impl ArtifactS3PreparedObject {
    #[cfg(test)]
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

    #[cfg(test)]
    pub(crate) fn stored_size_bytes(&self) -> i64 {
        self.completion.stored_size_bytes
    }

    #[cfg(test)]
    pub(crate) fn object_sha256(&self) -> &str {
        &self.completion.object_sha256
    }

    #[cfg(test)]
    pub(crate) fn content_sha256(&self) -> &str {
        &self.completion.content_sha256
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> &Bytes {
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

#[cfg(test)]
pub(crate) async fn write_finite<T: ArtifactS3FiniteTransport>(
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
    let logical_key = crate::domain::request_evidence::ArtifactObjectKeyV1::for_request(
        &request_id,
        artifact_kind,
    );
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

pub(super) async fn verify_expected_existing<T: ArtifactS3FiniteTransport>(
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

pub(super) fn put_result_may_be_uncertain(class: ArtifactRuntimeErrorClass) -> bool {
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

pub(super) fn object_conflict_error() -> ArtifactS3RuntimeError {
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
