//! Pure contracts for administrator-initiated model diagnostics.
//!
//! This module owns the closed diagnostic vocabulary and deterministic plan
//! rules. It intentionally performs no persistence, authentication, network
//! execution, rating, or settlement work.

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
    DIAGNOSTIC_CASES, DiagnosticCaseDefinition, DiagnosticCaseId, DiagnosticEntryKind,
    DiagnosticIntent, diagnostic_case, quick_case,
};
pub use result::{
    CostCompleteness, DiagnosticAssertionStatus, DiagnosticCaseResult, DiagnosticCostComponent,
    DiagnosticCostExemption, DiagnosticCostSource, DiagnosticCostSummary,
    DiagnosticExecutionStatus, DiagnosticMoneyTotal, ExactPicos, ExactPicosError,
};

#[cfg(test)]
mod tests;
