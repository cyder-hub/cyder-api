use cyder_domain::request_patch::{
    CatalogRequestPatchVariant, RequestPatchApplicability, RequestPatchEvaluation,
    RequestPatchProtectionContext, evaluate_request_patch_variants_for_channel, normalize_target,
    validate_reserved_target_for_context,
};

/// Resolve the immutable runtime plan consumed by HTTP explain and Proxy execution.
///
/// The ordering, masking, conflict and executability rules remain domain-owned;
/// this Service boundary is the single application entry point for compiling a
/// catalog snapshot for one Provider/request-contract/Model/suffix context.
pub fn resolve_request_patch_plan(
    variants: &[CatalogRequestPatchVariant],
    provider_id: i64,
    channel_type: cyder_domain::channel::ChannelType,
    request_contract: cyder_domain::channel::ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<&str>,
) -> RequestPatchEvaluation {
    let mut evaluation = evaluate_request_patch_variants_for_channel(
        variants,
        provider_id,
        channel_type,
        request_contract,
        model_id,
        suffix,
    );
    let invalid_runtime_target = evaluation.effective_rules.iter().any(|rule| {
        normalize_target(rule.placement, &rule.target)
            .ok()
            .filter(|normalized| normalized == &rule.target)
            .is_none_or(|normalized| {
                validate_reserved_target_for_context(
                    RequestPatchProtectionContext {
                        request_contract,
                        multipart: false,
                    },
                    rule.placement,
                    &normalized,
                )
                .is_err()
            })
    });
    if invalid_runtime_target {
        evaluation.applicability = RequestPatchApplicability::InvalidRules;
        evaluation.executable = false;
        evaluation.exposed_in_models = false;
        evaluation.failure_reason =
            Some("Request Patch catalog contains an invalid or reserved runtime target".into());
        for layer in &mut evaluation.layers {
            if layer.enabled
                && !matches!(
                    layer.status,
                    cyder_domain::request_patch::RequestPatchExplainStatus::Masked
                        | cyder_domain::request_patch::RequestPatchExplainStatus::Dormant
                )
            {
                layer.applicability = RequestPatchApplicability::InvalidRules;
            }
        }
    }
    evaluation
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
