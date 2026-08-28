use serde::Serialize;

use {
    cyder_database::request_artifact::{PersistedRequestArtifactV4, RequestArtifactRecordContext},
    cyder_domain::enums::ActualResponseMode,
    cyder_domain::request_evidence::{
        ARTIFACT_SCHEMA_VERSION_V4, ArtifactBodyRepresentationV1, ArtifactCaptureOutcomeV4,
        ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4, ArtifactKindV4,
        ArtifactObjectStateV4, ArtifactPartialReasonV4, ArtifactStorageBackendV4,
        ArtifactStorageFormatV1,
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
    last_verified_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestArtifactListView {
    artifact_schema_version: u32,
    request_id: String,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
    artifacts: Vec<RequestArtifactMetadataView>,
}

impl RequestArtifactListView {
    pub(super) fn from_context(request_id: &str, context: RequestArtifactRecordContext) -> Self {
        Self {
            artifact_schema_version: ARTIFACT_SCHEMA_VERSION_V4,
            request_id: request_id.to_string(),
            actual_response_mode: context.actual_response_mode,
            downstream_http_status: context.downstream_http_status,
            artifacts: context.artifacts.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PersistedRequestArtifactV4> for RequestArtifactMetadataView {
    fn from(artifact: PersistedRequestArtifactV4) -> Self {
        let manifest = artifact.initial_manifest;
        Self {
            artifact_kind: manifest.artifact_kind(),
            capture_outcome: manifest.capture_outcome(),
            partial_reason: manifest.partial_reason(),
            failure_code: manifest.failure_code(),
            body_representation: manifest.body_representation(),
            storage_format: manifest.storage_format(),
            content_type: manifest.content_type(),
            content_encoding: manifest.content_encoding(),
            original_size_bytes: manifest.original_size_bytes(),
            stored_size_bytes: manifest.stored_size_bytes(),
            content_sha256: manifest.content_sha256().map(str::to_string),
            object_sha256: manifest.object_sha256().map(str::to_string),
            storage_backend: manifest.storage_backend(),
            object_state: artifact.object_state,
            captured_at: manifest.captured_at(),
            object_state_updated_at: artifact.object_state_updated_at,
            last_verified_at: artifact.last_verified_at,
        }
    }
}
