use cyder_domain::enums::RequestPatchOperation;
use cyder_domain::request_patch::{
    CatalogRequestPatchRule, CatalogRequestPatchVariant, RequestPatchApplicability,
    RequestPatchEvaluation, RequestPatchValidationError, RequestPatchVariantInput,
    evaluate_request_patch_variants_for_channel, normalize_suffix, normalize_target,
    validate_reserved_target,
};

#[derive(Debug, thiserror::Error)]
pub enum RequestPatchCacheError {
    #[error("Request Patch validation failed")]
    Validation(#[from] RequestPatchValidationError),
    #[error("Request Patch preview input is invalid")]
    InvalidInput(Option<String>),
}

/// Turn a validated Manager Preview payload into an ephemeral catalog Variant.
///
/// The database preview path remains responsible for owner, value, and
/// persistence-shape validation. This helper repeats reserved-target validation
/// so every Manager Preview caller shares the same fail-closed policy before the
/// candidate reaches the evaluator; it never allocates or persists IDs.
pub fn cache_variant_from_preview_input(
    input: &RequestPatchVariantInput,
    variant_id: Option<i64>,
) -> Result<CatalogRequestPatchVariant, RequestPatchCacheError> {
    let id = variant_id.unwrap_or_default();
    // Preview identities are ephemeral but keep the same composite shape as a
    // persisted Version. Zero is reserved for the unsaved candidate Version.
    let version_id = 0;
    let suffix = normalize_suffix(input.suffix.as_deref())?;
    let rules = input
        .rules
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            let value_json = match rule.operation {
                RequestPatchOperation::Remove => None,
                RequestPatchOperation::Set => {
                    let value = rule.value_json.as_ref().ok_or_else(|| {
                        RequestPatchCacheError::InvalidInput(Some(
                            "SET rules must include value_json".to_string(),
                        ))
                    })?;
                    Some(serde_json::to_string(value).map_err(|error| {
                        RequestPatchCacheError::InvalidInput(Some(format!(
                            "failed to serialize value_json: {error}"
                        )))
                    })?)
                }
            };
            let target = normalize_target(rule.placement, &rule.target)?;
            validate_reserved_target(rule.placement, &target)?;
            Ok(CatalogRequestPatchRule {
                variant_id: id,
                version_id,
                ordinal: u16::try_from(index + 1).map_err(|_| {
                    RequestPatchCacheError::InvalidInput(Some(
                        "Request Patch preview contains too many rules".to_string(),
                    ))
                })?,
                placement: rule.placement,
                target,
                operation: rule.operation,
                value_json,
                description: rule.description.clone(),
                created_at: 0,
                updated_at: 0,
            })
        })
        .collect::<Result<Vec<_>, RequestPatchCacheError>>()?;

    Ok(CatalogRequestPatchVariant {
        id,
        version_id,
        provider_id: input.provider_id,
        request_contract: input.request_contract,
        model_id: input.model_id,
        suffix,
        enabled: input.enabled,
        expose_in_models: input.expose_in_models,
        rules,
    })
}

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
            .is_none_or(|normalized| validate_reserved_target(rule.placement, &normalized).is_err())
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
