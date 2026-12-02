//! Native fourteen-column Artifact capture facts and lifecycle reads/writes.
mod repository;
use cyder_domain::request_evidence::ArtifactKind;
pub use repository::*;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactLifecycleCursor {
    pub request_record_id: i64,
    pub artifact_kind: ArtifactKind,
}
