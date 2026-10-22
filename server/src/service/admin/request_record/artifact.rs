use crate::service::{
    artifact::{ArtifactReadEncoding, ArtifactReadOpenError, ArtifactReadStream, ArtifactReader},
    operation_audit::{
        OperationAuditServiceError, VerifiedOperationActor, sensitive_access::SensitiveAccess,
    },
};
use cyder_domain::operation_audit::{
    OperationKind, OperationLinks, OperationResult, OperationTarget,
};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub(crate) enum RequestArtifactAccessOpenError {
    #[error(transparent)]
    Audit(#[from] OperationAuditServiceError),
    #[error(transparent)]
    Open(#[from] ArtifactReadOpenError),
}

impl super::RequestRecordReadService {
    /// The controller obtains this immutable persisted metadata through
    /// `artifact`, preserving existence and negotiation error precedence.
    /// Access admission and the object-opening side effect belong here.
    pub(crate) async fn open_artifact_for_access(
        &self,
        actor: &VerifiedOperationActor,
        request_id: cyder_domain::request_evidence::RequestRecordId,
        artifact: PersistedRequestArtifactV22,
        encoding: ArtifactReadEncoding,
        reader: &ArtifactReader,
    ) -> Result<SensitiveAccess<ArtifactReadStream>, RequestArtifactAccessOpenError> {
        if artifact.request_id != request_id {
            return Err(ArtifactReadOpenError::Corrupt.into());
        }
        let artifact_kind = artifact.metadata.artifact_kind;
        let guard = self
            .operation_audit
            .start_sensitive_access(
                actor,
                OperationKind::ArtifactRead,
                OperationTarget::RequestArtifact {
                    request_id: request_id.clone(),
                    artifact_kind,
                },
                None,
                OperationLinks {
                    request_id: Some(request_id.clone()),
                    ..Default::default()
                },
            )
            .await?;
        match reader.open_persisted(request_id, artifact, encoding).await {
            Ok(value) => Ok(SensitiveAccess { value, guard }),
            Err(error) => {
                guard.interrupt(OperationResult::TransportFailed).await;
                Err(error.into())
            }
        }
    }
}

use {
    cyder_database::request_artifact::v22::{
        PersistedRequestArtifactV22, RequestArtifactRecordContextV22,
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
    pub(super) fn from_context(request_id: &str, context: RequestArtifactRecordContextV22) -> Self {
        Self {
            record_format_version: context.record_format_version,
            request_id: request_id.to_string(),
            actual_response_mode: context.actual_response_mode,
            downstream_http_status: context.downstream_http_status,
            artifacts: context.artifacts.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PersistedRequestArtifactV22> for RequestArtifactMetadataView {
    fn from(artifact: PersistedRequestArtifactV22) -> Self {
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
