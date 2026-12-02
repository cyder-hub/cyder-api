use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    channel::{ApiRequestContractId, ChannelApiDefinition, ChannelType},
    model::ModelCapabilitySet,
};

use super::{DIAGNOSTIC_CASES, DiagnosticCaseId, DiagnosticEntryKind, diagnostic_case};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlanExclusionReason {
    TargetNotSaved,
    TargetDeleted,
    ModelDisabledForBulk,
    ReferenceModelDisabled,
    CredentialDisabledForBulk,
    CredentialDisabledForModel,
    CredentialFormMismatch,
    ExactlyOneCredentialRequired,
    CapabilityNotDeclared,
    ApiOperationUnsupported,
    StreamingUnsupported,
    MatchingCredentialRequired,
    ReferenceModelRequired,
    HostedImageHostRequired,
    HostedImageHostDisabled,
    HostedImageHostProviderMismatch,
    HostedImageHostCapabilitiesMissing,
    DefaultHostedImageToolRequired,
    BillingProfileMissing,
    NoApplicableQuickCase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagnosticObjectState {
    pub saved: bool,
    pub deleted: bool,
    pub enabled: bool,
    pub credential_form_matches: bool,
}

impl DiagnosticObjectState {
    pub const fn saved(enabled: bool) -> Self {
        Self {
            saved: true,
            deleted: false,
            enabled,
            credential_form_matches: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticTargetRole {
    Provider,
    Model,
    ReferenceModel,
    Credential,
    AutomaticallySelectedCredential,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "status",
    content = "reason",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub enum CaseApplicability {
    Executable,
    Excluded(PlanExclusionReason),
}

impl CaseApplicability {
    pub const fn is_executable(self) -> bool {
        matches!(self, Self::Executable)
    }
}

/// Applies object-state rules without resolving identities or performing IO.
pub fn evaluate_target(
    entry: DiagnosticEntryKind,
    role: DiagnosticTargetRole,
    state: DiagnosticObjectState,
) -> CaseApplicability {
    if !state.saved {
        return CaseApplicability::Excluded(PlanExclusionReason::TargetNotSaved);
    }
    if state.deleted {
        return CaseApplicability::Excluded(PlanExclusionReason::TargetDeleted);
    }
    if matches!(
        role,
        DiagnosticTargetRole::Credential | DiagnosticTargetRole::AutomaticallySelectedCredential
    ) && !state.credential_form_matches
    {
        return CaseApplicability::Excluded(PlanExclusionReason::CredentialFormMismatch);
    }
    match (entry, role, state.enabled) {
        // A disabled Provider is intentionally diagnostic-visible in every mode.
        (_, DiagnosticTargetRole::Provider, _) => CaseApplicability::Executable,
        (DiagnosticEntryKind::AllModels, DiagnosticTargetRole::Model, false) => {
            CaseApplicability::Excluded(PlanExclusionReason::ModelDisabledForBulk)
        }
        (
            DiagnosticEntryKind::CredentialQuick | DiagnosticEntryKind::AllCredentials,
            DiagnosticTargetRole::ReferenceModel,
            false,
        ) => CaseApplicability::Excluded(PlanExclusionReason::ReferenceModelDisabled),
        (DiagnosticEntryKind::AllCredentials, DiagnosticTargetRole::Credential, false) => {
            CaseApplicability::Excluded(PlanExclusionReason::CredentialDisabledForBulk)
        }
        (
            DiagnosticEntryKind::ModelQuick
            | DiagnosticEntryKind::AllModels
            | DiagnosticEntryKind::ModelAdvanced,
            DiagnosticTargetRole::AutomaticallySelectedCredential
            | DiagnosticTargetRole::Credential,
            false,
        ) => CaseApplicability::Excluded(PlanExclusionReason::CredentialDisabledForModel),
        // Individual Model and Credential checks deliberately allow their
        // disabled target; ModelAdvanced also permits a disabled Model.
        _ => CaseApplicability::Executable,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagnosticDependencyContext {
    pub billing_profile_available: bool,
    /// Deliberately informational: an administrator may explicitly select a
    /// channel API disabled by the normal generation policy for this run.
    pub api_disabled_by_policy: bool,
    pub hosted_image_host: HostedImageHostAvailability,
    /// Some ConversationImageOutput APIs require the saved default hosted tool.
    pub conversation_image_requires_hosted_tool: bool,
    pub default_hosted_image_tool_available: bool,
}

impl Default for DiagnosticDependencyContext {
    fn default() -> Self {
        Self {
            billing_profile_available: true,
            api_disabled_by_policy: false,
            hosted_image_host: HostedImageHostAvailability::Available,
            conversation_image_requires_hosted_tool: false,
            default_hosted_image_tool_available: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanPrerequisites {
    pub matching_credential_count: usize,
    pub selected_credential_count: usize,
    pub reference_model_selected: bool,
    pub reference_model_has_quick_case: bool,
}

/// Validates mode-level selections without selecting an identity or advancing
/// a credential rotation cursor.
pub fn evaluate_plan_prerequisites(
    entry: DiagnosticEntryKind,
    prerequisites: PlanPrerequisites,
) -> CaseApplicability {
    match entry {
        DiagnosticEntryKind::CredentialQuick | DiagnosticEntryKind::AllCredentials => {
            if !prerequisites.reference_model_selected {
                CaseApplicability::Excluded(PlanExclusionReason::ReferenceModelRequired)
            } else if !prerequisites.reference_model_has_quick_case {
                CaseApplicability::Excluded(PlanExclusionReason::NoApplicableQuickCase)
            } else {
                CaseApplicability::Executable
            }
        }
        DiagnosticEntryKind::ModelAdvanced => {
            if prerequisites.matching_credential_count == 0 {
                CaseApplicability::Excluded(PlanExclusionReason::MatchingCredentialRequired)
            } else if prerequisites.selected_credential_count != 1 {
                CaseApplicability::Excluded(PlanExclusionReason::ExactlyOneCredentialRequired)
            } else {
                CaseApplicability::Executable
            }
        }
        DiagnosticEntryKind::ModelQuick | DiagnosticEntryKind::AllModels => {
            if prerequisites.matching_credential_count == 0 {
                CaseApplicability::Excluded(PlanExclusionReason::MatchingCredentialRequired)
            } else {
                CaseApplicability::Executable
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedImageHostAvailability {
    Available,
    Missing,
    Disabled,
    ProviderMismatch,
    MissingCapabilities,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvancedCaseEvaluation {
    pub case_id: DiagnosticCaseId,
    pub selected_by_default: bool,
    pub applicability: CaseApplicability,
}

pub fn evaluate_advanced_cases(
    api: &ChannelApiDefinition,
    capabilities: &ModelCapabilitySet,
    dependencies: DiagnosticDependencyContext,
) -> Vec<AdvancedCaseEvaluation> {
    DIAGNOSTIC_CASES
        .iter()
        .map(|definition| {
            let exclusion = if !capabilities.contains(definition.required_capability) {
                Some(PlanExclusionReason::CapabilityNotDeclared)
            } else if !api.implements_operation(definition.operation) {
                Some(PlanExclusionReason::ApiOperationUnsupported)
            } else if definition.requires_streaming && !api.supports_streaming {
                Some(PlanExclusionReason::StreamingUnsupported)
            } else if !dependencies.billing_profile_available {
                Some(PlanExclusionReason::BillingProfileMissing)
            } else if definition.id == DiagnosticCaseId::HostedImageTool {
                match dependencies.hosted_image_host {
                    HostedImageHostAvailability::Available => None,
                    HostedImageHostAvailability::Missing => {
                        Some(PlanExclusionReason::HostedImageHostRequired)
                    }
                    HostedImageHostAvailability::Disabled => {
                        Some(PlanExclusionReason::HostedImageHostDisabled)
                    }
                    HostedImageHostAvailability::ProviderMismatch => {
                        Some(PlanExclusionReason::HostedImageHostProviderMismatch)
                    }
                    HostedImageHostAvailability::MissingCapabilities => {
                        Some(PlanExclusionReason::HostedImageHostCapabilitiesMissing)
                    }
                }
            } else if definition.id == DiagnosticCaseId::ConversationImageOutput
                && dependencies.conversation_image_requires_hosted_tool
                && !dependencies.default_hosted_image_tool_available
            {
                Some(PlanExclusionReason::DefaultHostedImageToolRequired)
            } else {
                None
            };
            AdvancedCaseEvaluation {
                case_id: definition.id,
                selected_by_default: definition.selected_by_default,
                applicability: exclusion
                    .map_or(CaseApplicability::Executable, CaseApplicability::Excluded),
            }
        })
        .collect()
}

/// Refines the shared operation checks for native image-output contracts on
/// channels whose APIs differ within the same Conversation operation.
pub fn evaluate_advanced_cases_for_channel(
    channel_type: ChannelType,
    api: &ChannelApiDefinition,
    capabilities: &ModelCapabilitySet,
    dependencies: DiagnosticDependencyContext,
) -> Vec<AdvancedCaseEvaluation> {
    let mut evaluations = evaluate_advanced_cases(api, capabilities, dependencies);
    if !matches!(channel_type, ChannelType::Xai | ChannelType::NewApi) {
        return evaluations;
    }
    for evaluation in &mut evaluations {
        let supported = match evaluation.case_id {
            DiagnosticCaseId::HostedImageTool => {
                api.request_contract == ApiRequestContractId::Responses
            }
            DiagnosticCaseId::ConversationImageOutput => match channel_type {
                ChannelType::Xai => api.request_contract == ApiRequestContractId::Responses,
                ChannelType::NewApi => matches!(
                    api.request_contract,
                    ApiRequestContractId::Responses
                        | ApiRequestContractId::ChatCompletions
                        | ApiRequestContractId::GeminiGenerateContent
                ),
                _ => unreachable!(),
            },
            _ => true,
        };
        if !supported && evaluation.applicability.is_executable() {
            evaluation.applicability =
                CaseApplicability::Excluded(PlanExclusionReason::ApiOperationUnsupported);
        }
    }
    evaluations
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvancedPlanEstimate {
    pub executable_case_count: u16,
    pub max_requests: u16,
    pub input_images: u16,
    pub output_images: u16,
}

impl AdvancedPlanEstimate {
    pub const fn involved_images(self) -> u16 {
        self.input_images + self.output_images
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DiagnosticPlanError {
    #[error("the diagnostic selection contains no executable cases")]
    NoExecutableCases,
    #[error("diagnostic plan counters overflow their bounded representation")]
    CounterOverflow,
}

/// Counts only selected and executable cases. Selected but statically excluded
/// rows stay visible in the plan and contribute zero dispatches.
pub fn estimate_advanced_plan(
    evaluations: &[AdvancedCaseEvaluation],
    selected: &BTreeSet<DiagnosticCaseId>,
) -> Result<AdvancedPlanEstimate, DiagnosticPlanError> {
    let mut estimate = AdvancedPlanEstimate {
        executable_case_count: 0,
        max_requests: 0,
        input_images: 0,
        output_images: 0,
    };
    for evaluation in evaluations {
        if !selected.contains(&evaluation.case_id) || !evaluation.applicability.is_executable() {
            continue;
        }
        let definition = diagnostic_case(evaluation.case_id);
        estimate.executable_case_count = estimate
            .executable_case_count
            .checked_add(1)
            .ok_or(DiagnosticPlanError::CounterOverflow)?;
        estimate.max_requests = estimate
            .max_requests
            .checked_add(u16::from(definition.max_requests))
            .ok_or(DiagnosticPlanError::CounterOverflow)?;
        estimate.input_images = estimate
            .input_images
            .checked_add(u16::from(definition.input_images))
            .ok_or(DiagnosticPlanError::CounterOverflow)?;
        estimate.output_images = estimate
            .output_images
            .checked_add(u16::from(definition.output_images))
            .ok_or(DiagnosticPlanError::CounterOverflow)?;
    }
    if estimate.executable_case_count == 0 {
        return Err(DiagnosticPlanError::NoExecutableCases);
    }
    Ok(estimate)
}

/// Kept private to this module's contract tests and useful to callers that
/// build the initial advanced selection without duplicating defaults.
pub fn default_selected_cases(
    evaluations: &[AdvancedCaseEvaluation],
) -> BTreeSet<DiagnosticCaseId> {
    evaluations
        .iter()
        .filter(|evaluation| {
            evaluation.selected_by_default && evaluation.applicability.is_executable()
        })
        .map(|evaluation| evaluation.case_id)
        .collect()
}
