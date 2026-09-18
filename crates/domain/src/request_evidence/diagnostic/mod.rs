mod collector;
mod contract;
mod detail;
mod event;
mod timeline;

pub use collector::DiagnosticCollectorV5;
pub use contract::{
    DIAGNOSTIC_EVENT_SCHEMA_VERSION_V5, DiagnosticEventKindV5, DiagnosticScopeV5, DiagnosticTextV1,
    DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V5, MAX_DIAGNOSTIC_PAYLOAD_BYTES,
    MAX_DIAGNOSTIC_SUMMARY_BYTES_V1,
};
pub use detail::{
    AclDecisionDetailV1, AclDecisionOriginV1, AclEffectV1, AclRuleScopeV1, BillingDecisionDetailV1,
    BillingDiagnosticReasonV1, ChannelApiPlanningFailedDetailV3, ChannelApiPlanningFailureV2,
    ChannelApiSelectedDetailV3, CollectionTruncatedDetailV1, DiagnosticDetailV5,
    GovernanceDimensionV1, GovernanceFailedDetailV1, GovernanceFailureKindV1,
    GovernanceRejectedDetailV1, PatchConflictDetailV2, PatchEvaluatedDetailV2,
    PatchEvaluationFailureKindV2, PatchLayerDetailV2, PatchLayerStatusV1, PatchRuleAppliedDetailV2,
    PatchRuleOverriddenDetailV2, PatchTargetRelationV1, PatchVariantOriginV2,
    ProviderKeySelectedDetailV1, ProviderKeySelectionFailedDetailV1, ProviderKeySelectionFailureV1,
    ProviderKeySelectionStrategyV1, TransformIssueDetailV3, TransformSegmentSummaryDetailV3,
    UsageObservationDegradedDetailV1,
};
pub use event::DiagnosticEventV5;
pub use timeline::{
    DIAGNOSTIC_TIMELINE_DIGEST_DOMAIN, DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3,
    DiagnosticTimelineError, DiagnosticTimelineV3, DiagnosticTransformProjections,
    MAX_TRANSFORM_ISSUE_PROJECTIONS_PER_SEGMENT, TransformIssueProjection,
    TransformProjectionOutcome, TransformProjectionSegment, TransformSegmentProjection,
};

#[cfg(test)]
use collector::full_transform_batch_for_test;
#[cfg(any(test, feature = "test-support"))]
pub use contract::MAX_DIAGNOSTIC_TEXT_BYTES_V1;
#[cfg(test)]
use contract::{DiagnosticSummaryV1, MAX_PATCH_DETAIL_EVENTS_V5};

#[cfg(test)]
mod tests;
