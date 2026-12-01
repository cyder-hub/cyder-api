use axum::http::HeaderMap;
use cyder_domain::request_evidence::{
    DiagnosticText, DiagnosticValidationError, PatchConflictDetail, PatchEvaluatedDetail,
    PatchEvaluationFailureKind, PatchLayerDetail, PatchLayerStatus, PatchRuleAppliedDetail,
    PatchRuleOverriddenDetail, PatchTargetRelation, PatchVariantOrigin,
};
use reqwest::{
    Url,
    header::{HeaderName, HeaderValue as ReqwestHeaderValue},
};
use serde_json::{Map, Value};

use cyder_tools::log::debug;
use {
    crate::proxy::{ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility},
    crate::service::request_evidence::RequestEvidenceHandle,
    cyder_domain::request_patch::{
        RequestPatchConflict, RequestPatchEvaluation, RequestPatchExplainEntry,
        RequestPatchExplainStatus, RequestPatchLayerState, RequestPatchProtectionContext,
        RequestPatchSource, RequestPatchTargetRelation, RequestPatchVariantOrigin,
        RuntimeRequestPatchConflict, RuntimeResolvedRequestPatch,
        project_request_semantic_identity, validate_projected_semantic_identity_unchanged,
        validate_reserved_target_for_context,
    },
    cyder_domain::{
        channel::ApiRequestContractId,
        enums::{RequestPatchOperation, RequestPatchPlacement},
    },
};

mod apply;
mod capture;

pub(crate) use apply::{apply_request_patches, apply_request_patches_with_observer};

fn patch_error(message: impl Into<String>) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ServerError,
        ExecutionStage::Patch,
        ResponseVisibility::NotVisible,
        None,
        message,
    )
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeRequestPatchTrace {
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub applicability: cyder_domain::request_patch::RequestPatchApplicability,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub layers: Vec<RequestPatchLayerState>,
    pub explain: Vec<RequestPatchExplainEntry>,
    pub applied_rules: Vec<RuntimeResolvedRequestPatch>,
    pub conflicts: Vec<RuntimeRequestPatchConflict>,
    pub has_conflicts: bool,
    pub executable: bool,
    pub failure_reason: Option<String>,
}

impl RuntimeRequestPatchTrace {
    pub(crate) fn execution_error(
        &self,
        provider_key: &str,
        model_name: &str,
    ) -> Option<ProxyError> {
        if self.executable {
            return None;
        }
        if self.has_conflicts {
            return self.conflict_error(model_name);
        }
        let reason = self
            .failure_reason
            .clone()
            .unwrap_or_else(|| "Request Patch configuration is not executable".to_string());
        Some(ProxyError::gateway(
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Patch,
            ResponseVisibility::NotVisible,
            None,
            format!(
                "Request Patch configuration for provider '{}' model '{}'{} is unavailable: {}",
                provider_key,
                model_name,
                self.suffix
                    .as_deref()
                    .map(|suffix| format!(" suffix '{suffix}'"))
                    .unwrap_or_default(),
                reason
            ),
        ))
    }

    pub(crate) fn conflict_error(&self, model_name: &str) -> Option<ProxyError> {
        if !self.has_conflicts {
            return None;
        }
        let reasons = self
            .conflicts
            .iter()
            .map(|conflict| conflict.reason.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        Some(ProxyError::gateway(
            ProxyErrorCode::RequestPatchConflictError,
            ExecutionStage::Patch,
            ResponseVisibility::NotVisible,
            None,
            format!(
                "Request patch conflicts prevent model '{}' from being used: {}",
                model_name, reasons
            ),
        ))
    }
}

fn bounded_patch_count(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn diagnostic_patch_origin(origin: &RequestPatchVariantOrigin) -> PatchVariantOrigin {
    match origin {
        RequestPatchVariantOrigin::ProviderBase => PatchVariantOrigin::ProviderBase,
        RequestPatchVariantOrigin::ModelBase => PatchVariantOrigin::ModelBase,
        RequestPatchVariantOrigin::ProviderSuffix => PatchVariantOrigin::ProviderSuffix,
        RequestPatchVariantOrigin::ModelSuffix => PatchVariantOrigin::ModelSuffix,
    }
}

fn diagnostic_patch_layer_status(status: &RequestPatchExplainStatus) -> PatchLayerStatus {
    match status {
        RequestPatchExplainStatus::Effective => PatchLayerStatus::Effective,
        RequestPatchExplainStatus::Overridden => PatchLayerStatus::Overridden,
        RequestPatchExplainStatus::Conflicted => PatchLayerStatus::Conflicted,
        RequestPatchExplainStatus::Masked => PatchLayerStatus::Masked,
        RequestPatchExplainStatus::Dormant => PatchLayerStatus::Dormant,
    }
}

fn diagnostic_patch_target_relation(relation: RequestPatchTargetRelation) -> PatchTargetRelation {
    match relation {
        RequestPatchTargetRelation::Equal => PatchTargetRelation::Equal,
        RequestPatchTargetRelation::LowerAncestorOfHigher => {
            PatchTargetRelation::LowerAncestorOfHigher
        }
        RequestPatchTargetRelation::LowerDescendantOfHigher => {
            PatchTargetRelation::LowerDescendantOfHigher
        }
    }
}

fn is_relevant_patch_layer(layer: &RequestPatchLayerState) -> bool {
    layer.variant_id.is_some()
        && (layer.enabled
            || (layer.origin == RequestPatchVariantOrigin::ModelSuffix && !layer.enabled))
}

fn runtime_patch_source_identity(source: &RequestPatchSource) -> (i64, i64, PatchVariantOrigin) {
    match source {
        RequestPatchSource::Variant {
            variant_id,
            version_id,
            origin,
        } => (*variant_id, *version_id, diagnostic_patch_origin(origin)),
    }
}

pub(crate) fn record_runtime_request_patch_diagnostics(
    trace: &RuntimeRequestPatchTrace,
    evidence: &RequestEvidenceHandle,
) -> Result<bool, DiagnosticValidationError> {
    let patch = capture::capture(trace)?;
    if !evidence.record_patch_evaluation(trace.request_contract, patch) {
        return Ok(false);
    }
    let relevant_layer_count = trace
        .layers
        .iter()
        .filter(|layer| is_relevant_patch_layer(layer))
        .count();
    if relevant_layer_count == 0 {
        return Ok(false);
    }

    let overridden_count = trace
        .explain
        .iter()
        .filter(|entry| entry.status == RequestPatchExplainStatus::Overridden)
        .count();
    let evaluation = PatchEvaluatedDetail {
        provider_id: trace.provider_id,
        request_contract: trace.request_contract,
        applicability: trace.applicability,
        model_id: trace.model_id,
        suffix: trace.suffix.as_deref().map(DiagnosticText::new),
        executable: trace.executable,
        relevant_layer_count: bounded_patch_count(relevant_layer_count),
        applied_count: bounded_patch_count(trace.applied_rules.len()),
        overridden_count: bounded_patch_count(overridden_count),
        conflict_count: bounded_patch_count(trace.conflicts.len()),
        failure: (!trace.executable).then_some(if trace.has_conflicts {
            PatchEvaluationFailureKind::Conflict
        } else {
            PatchEvaluationFailureKind::InvalidConfiguration
        }),
    };

    let layers = trace
        .layers
        .iter()
        .filter(|layer| is_relevant_patch_layer(layer))
        .map(|layer| PatchLayerDetail {
            applicability: layer.applicability,
            variant_id: layer
                .variant_id
                .expect("relevant Request Patch layer must have a Variant ID"),
            version_id: layer
                .version_id
                .expect("relevant Request Patch layer must have a Version ID"),
            origin: diagnostic_patch_origin(&layer.origin),
            status: diagnostic_patch_layer_status(&layer.status),
            rule_count: bounded_patch_count(layer.rule_count),
            enabled: layer.enabled,
            tombstone: layer.origin == RequestPatchVariantOrigin::ModelSuffix && !layer.enabled,
        });
    let conflicts = trace.conflicts.iter().map(|conflict| {
        let (lower_variant_id, lower_version_id, lower_origin) =
            runtime_patch_source_identity(&conflict.lower_priority_source);
        let (higher_variant_id, higher_version_id, higher_origin) =
            runtime_patch_source_identity(&conflict.higher_priority_source);
        PatchConflictDetail {
            lower_variant_id,
            lower_version_id,
            lower_rule_ordinal: conflict.lower_priority_rule_ordinal,
            lower_origin,
            higher_variant_id,
            higher_version_id,
            higher_rule_ordinal: conflict.higher_priority_rule_ordinal,
            higher_origin,
            placement: conflict.placement,
            lower_target: DiagnosticText::new(&conflict.lower_priority_target),
            higher_target: DiagnosticText::new(&conflict.higher_priority_target),
            target_relation: diagnostic_patch_target_relation(conflict.target_relation),
        }
    });
    let applied = trace.applied_rules.iter().enumerate().map(|(index, rule)| {
        let (variant_id, version_id, origin) = runtime_patch_source_identity(&rule.source);
        PatchRuleAppliedDetail {
            variant_id,
            version_id,
            rule_ordinal: rule
                .source_rule_ordinal
                .expect("evaluated Request Patch rule must retain its ordinal"),
            origin,
            placement: rule.placement,
            target: DiagnosticText::new(&rule.target),
            action: rule.operation,
            application_order: bounded_patch_count(index.saturating_add(1)),
        }
    });
    let overridden = trace
        .explain
        .iter()
        .filter(|entry| entry.status == RequestPatchExplainStatus::Overridden)
        .map(|entry| {
            let effective = entry
                .effective_rule
                .expect("overridden Request Patch rule must retain its effective identity");
            PatchRuleOverriddenDetail {
                variant_id: entry.rule.variant_id,
                version_id: entry.rule.version_id,
                rule_ordinal: entry.rule.ordinal,
                origin: diagnostic_patch_origin(&entry.origin),
                placement: entry.rule.placement,
                target: DiagnosticText::new(&entry.rule.target),
                action: entry.rule.operation,
                effective_variant_id: effective.variant_id,
                effective_version_id: effective.version_id,
                effective_rule_ordinal: effective.rule_ordinal,
            }
        });

    evidence.record_patch_diagnostics(evaluation, layers, conflicts, applied, overridden)
}

pub(crate) fn runtime_request_patch_trace_from_plan(
    evaluation: &RequestPatchEvaluation,
) -> RuntimeRequestPatchTrace {
    let runtime_rules = evaluation
        .effective_rules
        .iter()
        .cloned()
        .map(RuntimeResolvedRequestPatch::from)
        .collect::<Vec<_>>();
    let runtime_conflicts = evaluation
        .conflicts
        .iter()
        .cloned()
        .map(to_runtime_request_patch_conflict)
        .collect::<Vec<_>>();
    let has_conflicts = evaluation.has_conflicts || !runtime_conflicts.is_empty();
    let executable = evaluation.executable && !has_conflicts;
    RuntimeRequestPatchTrace {
        provider_id: evaluation.provider_id,
        request_contract: evaluation.request_contract,
        applicability: evaluation.applicability,
        model_id: evaluation.model_id,
        suffix: evaluation.suffix.clone(),
        layers: evaluation.layers.clone(),
        explain: evaluation.explain.clone(),
        applied_rules: if executable {
            runtime_rules
        } else {
            Vec::new()
        },
        conflicts: runtime_conflicts,
        has_conflicts,
        executable,
        failure_reason: evaluation.failure_reason.clone(),
    }
}

fn to_runtime_request_patch_conflict(
    conflict: RequestPatchConflict,
) -> RuntimeRequestPatchConflict {
    RuntimeRequestPatchConflict {
        placement: conflict.placement,
        lower_priority_source: RequestPatchSource::Variant {
            variant_id: conflict.lower_priority_variant_id,
            version_id: conflict.lower_priority_version_id,
            origin: conflict.lower_priority_origin,
        },
        lower_priority_rule_ordinal: conflict.lower_priority_rule_ordinal,
        higher_priority_source: RequestPatchSource::Variant {
            variant_id: conflict.higher_priority_variant_id,
            version_id: conflict.higher_priority_version_id,
            origin: conflict.higher_priority_origin,
        },
        higher_priority_rule_ordinal: conflict.higher_priority_rule_ordinal,
        lower_priority_target: conflict.lower_priority_target,
        higher_priority_target: conflict.higher_priority_target,
        target_relation: conflict.target_relation,
        reason: conflict.reason,
    }
}

#[cfg(test)]
mod tests;
