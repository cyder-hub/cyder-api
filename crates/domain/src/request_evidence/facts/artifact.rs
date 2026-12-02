use super::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestArtifactFact {
    pub request_record_id: FactId,
    pub artifact_kind: super::super::ArtifactKind,
    pub storage_backend: Option<super::super::ArtifactStorageBackend>,
    pub object_state: super::super::ArtifactObjectState,
    pub object_state_updated_at: i64,
    pub captured_at: i64,
    pub partial_reason: Option<super::super::ArtifactPartialReason>,
    pub failure_code: Option<super::super::ArtifactFailureCode>,
    pub content_type: super::super::ArtifactContentType,
    pub content_encoding: super::super::ArtifactContentEncoding,
    pub original_size_bytes: Option<Nonnegative>,
    pub stored_size_bytes: Option<Nonnegative>,
    pub content_sha256: Option<String>,
    pub object_sha256: Option<String>,
}

impl RequestArtifactFact {
    /// Projects an actual capture into the sole native metadata row.
    pub fn from_capture(
        record_id: FactId,
        request: &super::super::RequestRecordId,
        capture: &super::super::ArtifactInitialManifest,
    ) -> Result<Self, EvidenceError> {
        capture
            .validate()
            .map_err(|_| super::invalid("artifact", "invalid captured facts"))?;
        if capture.request_id() != request {
            return Err(super::invalid(
                "artifact.request_id",
                "capture belongs to another request",
            ));
        }
        let row = Self {
            request_record_id: record_id,
            artifact_kind: capture.artifact_kind(),
            storage_backend: capture.storage_backend(),
            object_state: capture.initial_object_state(),
            object_state_updated_at: capture.captured_at(),
            captured_at: capture.captured_at(),
            partial_reason: capture.partial_reason(),
            failure_code: capture.failure_code(),
            content_type: capture.content_type(),
            content_encoding: capture.content_encoding(),
            original_size_bytes: capture
                .original_size_bytes()
                .map(Nonnegative::try_new)
                .transpose()?,
            stored_size_bytes: capture
                .stored_size_bytes()
                .map(Nonnegative::try_new)
                .transpose()?,
            content_sha256: capture.content_sha256().map(str::to_owned),
            object_sha256: capture.object_sha256().map(str::to_owned),
        };
        row.validate_for_request(request)?;
        Ok(row)
    }
    /// Capture outcome is derived from its mutually exclusive facts, not stored.
    pub const fn capture_outcome(&self) -> super::super::ArtifactCaptureOutcome {
        if self.failure_code.is_some() {
            super::super::ArtifactCaptureOutcome::Failed
        } else if self.partial_reason.is_some() {
            super::super::ArtifactCaptureOutcome::Partial
        } else {
            super::super::ArtifactCaptureOutcome::Complete
        }
    }
    pub fn validate_for_request(
        &self,
        request: &super::super::RequestRecordId,
    ) -> Result<(), EvidenceError> {
        super::body_validation::validate_artifact(self, request)
    }
}
