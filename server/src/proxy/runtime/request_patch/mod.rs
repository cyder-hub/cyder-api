use axum::http::HeaderMap;
use cyder_domain::request_evidence::{
    DiagnosticTextV1, DiagnosticValidationError, PatchConflictDetailV1, PatchEvaluatedDetailV1,
    PatchEvaluationFailureKindV1, PatchLayerDetailV1, PatchLayerStatusV1, PatchRuleAppliedDetailV1,
    PatchRuleOverriddenDetailV1, PatchTargetRelationV1, PatchVariantOriginV1,
};
use reqwest::{
    Url,
    header::{HeaderName, HeaderValue as ReqwestHeaderValue},
};
use serde_json::{Map, Value};

use cyder_tools::log::debug;
use {
    crate::proxy::{ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility},
    crate::service::{cache::types::CacheUpstreamSource, request_evidence::RequestEvidenceHandle},
    cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType},
    cyder_domain::request_patch::{
        RequestPatchConflict, RequestPatchEvaluation, RequestPatchExplainEntry,
        RequestPatchExplainStatus, RequestPatchLayerState, RequestPatchSource,
        RequestPatchTargetRelation, RequestPatchVariantOrigin, RuntimeRequestPatchConflict,
        RuntimeResolvedRequestPatch, validate_reserved_target,
    },
};

mod apply;

pub(crate) use apply::apply_request_patches;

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
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub profile_type: UpstreamProfileType,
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

fn diagnostic_patch_origin(origin: &RequestPatchVariantOrigin) -> PatchVariantOriginV1 {
    match origin {
        RequestPatchVariantOrigin::SourceBase => PatchVariantOriginV1::SourceBase,
        RequestPatchVariantOrigin::ModelBase => PatchVariantOriginV1::ModelBase,
        RequestPatchVariantOrigin::SourceSuffix => PatchVariantOriginV1::SourceSuffix,
        RequestPatchVariantOrigin::ModelSuffix => PatchVariantOriginV1::ModelSuffix,
    }
}

fn diagnostic_patch_layer_status(status: &RequestPatchExplainStatus) -> PatchLayerStatusV1 {
    match status {
        RequestPatchExplainStatus::Effective => PatchLayerStatusV1::Effective,
        RequestPatchExplainStatus::Overridden => PatchLayerStatusV1::Overridden,
        RequestPatchExplainStatus::Conflicted => PatchLayerStatusV1::Conflicted,
        RequestPatchExplainStatus::Masked => PatchLayerStatusV1::Masked,
        RequestPatchExplainStatus::Dormant => PatchLayerStatusV1::Dormant,
    }
}

fn diagnostic_patch_target_relation(relation: RequestPatchTargetRelation) -> PatchTargetRelationV1 {
    match relation {
        RequestPatchTargetRelation::Equal => PatchTargetRelationV1::Equal,
        RequestPatchTargetRelation::LowerAncestorOfHigher => {
            PatchTargetRelationV1::LowerAncestorOfHigher
        }
        RequestPatchTargetRelation::LowerDescendantOfHigher => {
            PatchTargetRelationV1::LowerDescendantOfHigher
        }
    }
}

fn is_relevant_patch_layer(layer: &RequestPatchLayerState) -> bool {
    layer.variant_id.is_some()
        && (layer.enabled
            || (layer.origin == RequestPatchVariantOrigin::ModelSuffix && !layer.enabled))
}

fn runtime_patch_source_identity(source: &RequestPatchSource) -> (i64, i64, PatchVariantOriginV1) {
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
    let evaluation = PatchEvaluatedDetailV1 {
        source_id: trace.source_id,
        model_id: trace.model_id,
        suffix: trace.suffix.as_deref().map(DiagnosticTextV1::new),
        executable: trace.executable,
        relevant_layer_count: bounded_patch_count(relevant_layer_count),
        applied_count: bounded_patch_count(trace.applied_rules.len()),
        overridden_count: bounded_patch_count(overridden_count),
        conflict_count: bounded_patch_count(trace.conflicts.len()),
        failure: (!trace.executable).then_some(if trace.has_conflicts {
            PatchEvaluationFailureKindV1::Conflict
        } else {
            PatchEvaluationFailureKindV1::InvalidConfiguration
        }),
    };

    let layers = trace
        .layers
        .iter()
        .filter(|layer| is_relevant_patch_layer(layer))
        .map(|layer| PatchLayerDetailV1 {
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
        PatchConflictDetailV1 {
            lower_variant_id,
            lower_version_id,
            lower_rule_ordinal: conflict.lower_priority_rule_ordinal,
            lower_origin,
            higher_variant_id,
            higher_version_id,
            higher_rule_ordinal: conflict.higher_priority_rule_ordinal,
            higher_origin,
            placement: conflict.placement,
            lower_target: DiagnosticTextV1::new(&conflict.lower_priority_target),
            higher_target: DiagnosticTextV1::new(&conflict.higher_priority_target),
            target_relation: diagnostic_patch_target_relation(conflict.target_relation),
        }
    });
    let applied = trace.applied_rules.iter().enumerate().map(|(index, rule)| {
        let (variant_id, version_id, origin) = runtime_patch_source_identity(&rule.source);
        PatchRuleAppliedDetailV1 {
            variant_id,
            version_id,
            rule_ordinal: rule
                .source_rule_ordinal
                .expect("evaluated Request Patch rule must retain its ordinal"),
            origin,
            placement: rule.placement,
            target: DiagnosticTextV1::new(&rule.target),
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
            PatchRuleOverriddenDetailV1 {
                variant_id: entry.rule.variant_id,
                version_id: entry.rule.version_id,
                rule_ordinal: entry.rule.ordinal,
                origin: diagnostic_patch_origin(&entry.origin),
                placement: entry.rule.placement,
                target: DiagnosticTextV1::new(&entry.rule.target),
                action: entry.rule.operation,
                effective_variant_id: effective.variant_id,
                effective_version_id: effective.version_id,
                effective_rule_ordinal: effective.rule_ordinal,
            }
        });

    evidence.record_patch_diagnostics(evaluation, layers, conflicts, applied, overridden)
}

pub(crate) fn runtime_request_patch_trace_from_plan(
    source: &CacheUpstreamSource,
    model_id: Option<i64>,
    suffix: Option<String>,
    evaluation: RequestPatchEvaluation,
) -> RuntimeRequestPatchTrace {
    let runtime_rules = evaluation
        .effective_rules
        .into_iter()
        .map(RuntimeResolvedRequestPatch::from)
        .collect::<Vec<_>>();
    let runtime_conflicts = evaluation
        .conflicts
        .into_iter()
        .map(to_runtime_request_patch_conflict)
        .collect::<Vec<_>>();
    let has_conflicts = evaluation.has_conflicts || !runtime_conflicts.is_empty();
    let executable = evaluation.executable && !has_conflicts;
    RuntimeRequestPatchTrace {
        source_id: source.id,
        model_id,
        profile_type: source.profile_type,
        suffix,
        layers: evaluation.layers,
        explain: evaluation.explain,
        applied_rules: if executable {
            runtime_rules
        } else {
            Vec::new()
        },
        conflicts: runtime_conflicts,
        has_conflicts,
        executable,
        failure_reason: evaluation.failure_reason,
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
