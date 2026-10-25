//! Pure contracts for administrator-initiated model diagnostics.
//!
//! This module owns the closed diagnostic vocabulary and deterministic plan
//! rules. It intentionally performs no persistence, authentication, network
//! execution, rating, or settlement work.

// Frozen Source16–29 persistence only; Current stores no diagnostic context.
#[cfg(any(test, feature = "test-support"))]
mod context;
mod plan;
mod registry;
mod result;

pub use plan::{
    AdvancedCaseEvaluation, AdvancedPlanEstimate, CaseApplicability, DiagnosticDependencyContext,
    DiagnosticObjectState, DiagnosticPlanError, DiagnosticTargetRole, HostedImageHostAvailability,
    PlanExclusionReason, PlanPrerequisites, default_selected_cases, estimate_advanced_plan,
    evaluate_advanced_cases, evaluate_advanced_cases_for_channel, evaluate_plan_prerequisites,
    evaluate_target,
};
pub use registry::{
    DIAGNOSTIC_CASES, DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseDefinition, DiagnosticCaseId,
    DiagnosticEntryKind, DiagnosticIntent, diagnostic_case, quick_case,
};
pub use result::{
    CostCompleteness, DiagnosticAssertionStatus, DiagnosticCaseResult, DiagnosticCostComponent,
    DiagnosticCostSource, DiagnosticCostSummary, DiagnosticExecutionStatus, ExactPicos,
    ExactPicosError,
};

#[cfg(test)]
mod tests;
#[cfg(any(test, feature = "test-support"))]
pub use context::{
    DIAGNOSTIC_REQUEST_CONTEXT_DIGEST_DOMAIN, DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
    DiagnosticRequestContext, DiagnosticRequestContextError, DiagnosticRequestContextInput,
    MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES,
};
