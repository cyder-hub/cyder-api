mod collector;
mod contract;
mod detail;
mod event;
mod timeline;

pub use collector::DiagnosticCollectorV4;
pub use contract::{
    DIAGNOSTIC_EVENT_SCHEMA_VERSION_V4, DiagnosticEventKindV4, DiagnosticScopeV4, DiagnosticTextV1,
    DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V4, MAX_DIAGNOSTIC_PAYLOAD_BYTES,
    MAX_DIAGNOSTIC_SUMMARY_BYTES_V1,
};
pub use detail::{
    AclDecisionDetailV1, AclDecisionOriginV1, AclEffectV1, AclRuleScopeV1, BillingDecisionDetailV1,
    BillingDiagnosticReasonV1, ChannelApiPlanningFailedDetailV2, ChannelApiPlanningFailureV2,
    ChannelApiSelectedDetailV2, CollectionTruncatedDetailV1, DiagnosticDetailV4,
    GovernanceDimensionV1, GovernanceFailedDetailV1, GovernanceFailureKindV1,
    GovernanceRejectedDetailV1, PatchConflictDetailV2, PatchEvaluatedDetailV2,
    PatchEvaluationFailureKindV2, PatchLayerDetailV2, PatchLayerStatusV1, PatchRuleAppliedDetailV2,
    PatchRuleOverriddenDetailV2, PatchTargetRelationV1, PatchVariantOriginV2,
    ProviderKeySelectedDetailV1, ProviderKeySelectionFailedDetailV1, ProviderKeySelectionFailureV1,
    ProviderKeySelectionStrategyV1, TransformIssueDetailV3, TransformSegmentSummaryDetailV3,
    UsageObservationDegradedDetailV1,
};
pub use event::DiagnosticEventV4;
pub use timeline::{
    DIAGNOSTIC_TIMELINE_DIGEST_DOMAIN, DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V2,
    DiagnosticTimelineError, DiagnosticTimelineV2, DiagnosticTransformProjections,
    MAX_TRANSFORM_ISSUE_PROJECTIONS_PER_SEGMENT, TransformIssueProjection,
    TransformProjectionOutcome, TransformProjectionSegment, TransformSegmentProjection,
};

#[cfg(test)]
use collector::full_transform_batch_for_test;
#[cfg(any(test, feature = "test-support"))]
pub use contract::MAX_DIAGNOSTIC_TEXT_BYTES_V1;
#[cfg(test)]
use contract::{DiagnosticSummaryV1, MAX_PATCH_DETAIL_EVENTS_V4};

#[cfg(test)]
mod tests;
