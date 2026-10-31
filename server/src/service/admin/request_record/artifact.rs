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
        artifact: PersistedRequestArtifactV24,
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
    cyder_database::request_artifact::v24::{
        PersistedRequestArtifactV24, RequestArtifactRecordContextV24,
    },
    cyder_domain::enums::ActualResponseMode,
    cyder_domain::request_evidence::{
        ArtifactBodyRepresentationV1, ArtifactCaptureOutcomeV4, ArtifactContentEncodingV4,
        ArtifactContentTypeV4, ArtifactFailureCodeV4, ArtifactKindV4, ArtifactObjectStateV4,
        ArtifactPartialReasonV4, ArtifactStorageBackendV4, ArtifactStorageFormatV1,
    },
};

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestArtifactMetadataView {
    artifact_kind: ArtifactKindV4,
    capture_outcome: ArtifactCaptureOutcomeV4,
    partial_reason: Option<ArtifactPartialReasonV4>,
    failure_code: Option<ArtifactFailureCodeV4>,
    body_representation: ArtifactBodyRepresentationV1,
    storage_format: Option<ArtifactStorageFormatV1>,
    content_type: ArtifactContentTypeV4,
    content_encoding: ArtifactContentEncodingV4,
    original_size_bytes: Option<i64>,
    stored_size_bytes: Option<i64>,
    content_sha256: Option<String>,
    object_sha256: Option<String>,
    storage_backend: Option<ArtifactStorageBackendV4>,
    object_state: ArtifactObjectStateV4,
    captured_at: i64,
    object_state_updated_at: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestArtifactListView {
    record_format_version: u32,
    request_id: String,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
    artifacts: Vec<RequestArtifactMetadataView>,
}

impl RequestArtifactListView {
    pub(super) fn from_context(request_id: &str, context: RequestArtifactRecordContextV24) -> Self {
        Self {
            record_format_version: context.record_format_version,
            request_id: request_id.to_string(),
            actual_response_mode: context.actual_response_mode,
            downstream_http_status: context.downstream_http_status,
            artifacts: context.artifacts.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PersistedRequestArtifactV24> for RequestArtifactMetadataView {
    fn from(artifact: PersistedRequestArtifactV24) -> Self {
        let metadata = artifact.metadata;
        Self {
            artifact_kind: metadata.artifact_kind,
            capture_outcome: metadata.capture_outcome(),
            partial_reason: metadata.partial_reason,
            failure_code: metadata.failure_code,
            body_representation: ArtifactBodyRepresentationV1::ExactApplicationBodyV1,
            storage_format: metadata
                .storage_backend
                .map(|_| ArtifactStorageFormatV1::GzipV1),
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
