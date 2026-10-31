//! Current29 persistence; historical implementations compile only for fixtures.
#[cfg(any(test, feature = "test-support"))]
#[path = "v22.rs"]
pub mod v22;
pub mod v24;
#[cfg(any(test, feature = "test-support"))]
pub use crate::historical_request_artifact::*;
use cyder_domain::request_evidence::ArtifactKindV4;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactLifecycleCursor {
    pub request_record_id: i64,
    pub artifact_kind: ArtifactKindV4,
}
