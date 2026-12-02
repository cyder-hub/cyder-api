mod collector;
mod contract;
mod detail;
mod event;

pub use collector::DiagnosticCollector;
pub use contract::{
    DiagnosticEventKind, DiagnosticScope, DiagnosticText, DiagnosticValidationError,
    MAX_DIAGNOSTIC_EVENTS, MAX_DIAGNOSTIC_PAYLOAD_BYTES, MAX_DIAGNOSTIC_SUMMARY_BYTES,
};
pub use detail::{
    BillingDecisionDetail, BillingDiagnosticReason, ChannelApiPlanningFailedDetail,
    ChannelApiPlanningFailure, ChannelApiSelectedDetail, CollectionTruncatedDetail,
    DiagnosticDetail, GovernanceDimension, GovernanceFailedDetail, GovernanceFailureKind,
    GovernanceRejectedDetail, PatchConflictDetail, PatchEvaluatedDetail,
    PatchEvaluationFailureKind, PatchLayerDetail, PatchLayerStatus, PatchRuleAppliedDetail,
    PatchRuleOverriddenDetail, PatchTargetRelation, PatchVariantOrigin, ProviderKeySelectedDetail,
    ProviderKeySelectionFailedDetail, ProviderKeySelectionFailure, ProviderKeySelectionStrategy,
    UsageObservationDegradedDetail,
};
pub use event::DiagnosticEvent;

#[cfg(any(test, feature = "test-support"))]
pub use contract::MAX_DIAGNOSTIC_TEXT_BYTES;
