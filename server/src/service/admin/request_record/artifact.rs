use crate::service::artifact::{
    ArtifactReadEncoding, ArtifactReadOpenError, ArtifactReadStream, ArtifactReader,
};
use serde::Serialize;

impl super::RequestRecordReadService {
    /// The controller obtains this immutable persisted metadata through
    /// `artifact`, preserving existence and negotiation error precedence.
    /// The fixed route permission is checked before this service is entered;
    /// the persisted identity and reader retain all object/integrity checks.
    pub(crate) async fn open_artifact_for_access(
        &self,
        request_id: cyder_domain::request_evidence::RequestRecordId,
        artifact: PersistedRequestArtifact,
        encoding: ArtifactReadEncoding,
        reader: &ArtifactReader,
    ) -> Result<ArtifactReadStream, ArtifactReadOpenError> {
        if artifact.request_id != request_id {
            return Err(ArtifactReadOpenError::Corrupt);
        }
        reader.open_persisted(request_id, artifact, encoding).await
    }
}

use {
    cyder_database::request_artifact::{PersistedRequestArtifact, RequestArtifactRecordContext},
    cyder_domain::enums::ActualResponseMode,
    cyder_domain::request_evidence::{
        ArtifactBodyRepresentation, ArtifactCaptureOutcome, ArtifactContentEncoding,
        ArtifactContentType, ArtifactFailureCode, ArtifactKind, ArtifactObjectState,
        ArtifactPartialReason, ArtifactStorageBackend, ArtifactStorageFormat,
    },
};

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestArtifactMetadataView {
    artifact_kind: ArtifactKind,
    capture_outcome: ArtifactCaptureOutcome,
    partial_reason: Option<ArtifactPartialReason>,
    failure_code: Option<ArtifactFailureCode>,
    body_representation: ArtifactBodyRepresentation,
    storage_format: Option<ArtifactStorageFormat>,
    content_type: ArtifactContentType,
    content_encoding: ArtifactContentEncoding,
    original_size_bytes: Option<i64>,
    stored_size_bytes: Option<i64>,
    content_sha256: Option<String>,
    object_sha256: Option<String>,
    storage_backend: Option<ArtifactStorageBackend>,
    object_state: ArtifactObjectState,
    captured_at: i64,
    object_state_updated_at: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestArtifactListView {
    request_id: String,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
    artifacts: Vec<RequestArtifactMetadataView>,
}

impl RequestArtifactListView {
    pub(super) fn from_context(request_id: &str, context: RequestArtifactRecordContext) -> Self {
        Self {
            request_id: request_id.to_string(),
            actual_response_mode: context.actual_response_mode,
            downstream_http_status: context.downstream_http_status,
            artifacts: context.artifacts.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PersistedRequestArtifact> for RequestArtifactMetadataView {
    fn from(artifact: PersistedRequestArtifact) -> Self {
        let metadata = artifact.metadata;
        Self {
            artifact_kind: metadata.artifact_kind,
            capture_outcome: metadata.capture_outcome(),
            partial_reason: metadata.partial_reason,
            failure_code: metadata.failure_code,
            body_representation: ArtifactBodyRepresentation::ExactApplicationBody,
            storage_format: metadata
                .storage_backend
                .map(|_| ArtifactStorageFormat::Gzip),
            content_type: metadata.content_type,
            content_encoding: metadata.content_encoding,
            original_size_bytes: metadata.original_size_bytes.map(|v| v.get()),
            stored_size_bytes: metadata.stored_size_bytes.map(|v| v.get()),
            content_sha256: metadata.content_sha256,
            object_sha256: metadata.object_sha256,
            storage_backend: metadata.storage_backend,
            object_state: metadata.object_state,
            captured_at: metadata.captured_at,
            object_state_updated_at: metadata.object_state_updated_at,
        }
    }
}
