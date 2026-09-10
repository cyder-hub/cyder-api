mod collector;
mod contract;
mod detail;
mod event;
mod timeline;

pub use collector::DiagnosticCollectorV3;
pub use contract::{
    DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, DiagnosticEventKindV3, DiagnosticScopeV3, DiagnosticTextV1,
    DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V3, MAX_DIAGNOSTIC_PAYLOAD_BYTES,
    MAX_DIAGNOSTIC_SUMMARY_BYTES_V1,
};
pub use detail::{
    AclDecisionDetailV1, AclDecisionOriginV1, AclEffectV1, AclRuleScopeV1, BillingDecisionDetailV1,
    BillingDiagnosticReasonV1, CollectionTruncatedDetailV1, DiagnosticDetailV3,
    GovernanceDimensionV1, GovernanceFailedDetailV1, GovernanceFailureKindV1,
    GovernanceRejectedDetailV1, PatchConflictDetailV1, PatchEvaluatedDetailV1,
    PatchEvaluationFailureKindV1, PatchLayerDetailV1, PatchLayerStatusV1, PatchRuleAppliedDetailV1,
    PatchRuleOverriddenDetailV1, PatchTargetRelationV1, PatchVariantOriginV1,
    ProviderKeySelectedDetailV1, ProviderKeySelectionFailedDetailV1, ProviderKeySelectionFailureV1,
    ProviderKeySelectionStrategyV1, SourceSelectedDetailV1, SourceSelectionFailedDetailV1,
    SourceSelectionFailureV1, SourceSelectionModeV1, SourceSelectionReasonV1,
    TransformIssueDetailV3, TransformSegmentSummaryDetailV3, TransformSegmentV3,
    UsageObservationDegradedDetailV1,
};
pub use event::DiagnosticEventV3;
pub use timeline::{
    DIAGNOSTIC_TIMELINE_DIGEST_DOMAIN, DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V1,
    DiagnosticTimelineError, DiagnosticTimelineV1, DiagnosticTransformProjections,
    MAX_TRANSFORM_ISSUE_PROJECTIONS_PER_SEGMENT, TransformIssueProjection,
    TransformProjectionOutcome, TransformProjectionSegment, TransformSegmentProjection,
};

#[cfg(test)]
use collector::full_transform_batch_for_test;
#[cfg(any(test, feature = "test-support"))]
pub use contract::MAX_DIAGNOSTIC_TEXT_BYTES_V1;
#[cfg(test)]
use contract::{DiagnosticSummaryV1, MAX_PATCH_DETAIL_EVENTS_V3};

#[cfg(test)]
mod tests;
