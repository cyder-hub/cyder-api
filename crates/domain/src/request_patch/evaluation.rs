use serde::Serialize;

use crate::channel::{ApiRequestContractId, ChannelParameterViolation, ChannelType};
use crate::enums::RequestPatchPlacement;

use super::*;

fn placement_rank(placement: RequestPatchPlacement) -> u8 {
    match placement {
        RequestPatchPlacement::Header => 0,
        RequestPatchPlacement::Query => 1,
        RequestPatchPlacement::Body => 2,
    }
}

fn body_target_relation(lower: &str, higher: &str) -> Option<RequestPatchTargetRelation> {
    if lower == higher {
        return Some(RequestPatchTargetRelation::Equal);
    }
    if higher
        .strip_prefix(lower)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return Some(RequestPatchTargetRelation::LowerAncestorOfHigher);
    }
    if lower
        .strip_prefix(higher)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return Some(RequestPatchTargetRelation::LowerDescendantOfHigher);
    }
    None
}

fn normalized_target(rule: &CatalogRequestPatchRule) -> String {
    match rule.placement {
        RequestPatchPlacement::Header => rule.target.to_ascii_lowercase(),
        _ => rule.target.clone(),
    }
}

fn stable_rule_order(
    left: &CatalogRequestPatchRule,
    right: &CatalogRequestPatchRule,
) -> std::cmp::Ordering {
    placement_rank(left.placement)
        .cmp(&placement_rank(right.placement))
        .then_with(|| normalized_target(left).cmp(&normalized_target(right)))
        .then_with(|| left.created_at.cmp(&right.created_at))
        .then_with(|| left.version_id.cmp(&right.version_id))
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn stable_candidate_order(
    left: &(&CatalogRequestPatchRule, RequestPatchVariantOrigin, usize),
    right: &(&CatalogRequestPatchRule, RequestPatchVariantOrigin, usize),
) -> std::cmp::Ordering {
    placement_rank(left.0.placement)
        .cmp(&placement_rank(right.0.placement))
        .then_with(|| normalized_target(left.0).cmp(&normalized_target(right.0)))
        .then_with(|| left.2.cmp(&right.2))
        .then_with(|| left.0.created_at.cmp(&right.0.created_at))
        .then_with(|| left.0.version_id.cmp(&right.0.version_id))
        .then_with(|| left.0.ordinal.cmp(&right.0.ordinal))
}

fn stable_effective_order(
    left: &ResolvedRequestPatch,
    right: &ResolvedRequestPatch,
) -> std::cmp::Ordering {
    placement_rank(left.placement)
        .cmp(&placement_rank(right.placement))
        .then_with(|| left.target.cmp(&right.target))
        .then_with(|| left.source_version_id.cmp(&right.source_version_id))
        .then_with(|| left.source_rule_ordinal.cmp(&right.source_rule_ordinal))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RequestPatchLayerState {
    pub origin: RequestPatchVariantOrigin,
    pub variant_id: Option<i64>,
    pub version_id: Option<i64>,
    pub enabled: bool,
    pub applicability: RequestPatchApplicability,
    pub applicability_violations: Vec<ChannelParameterViolation>,
    pub rule_count: usize,
    pub expose_in_models: bool,
    pub status: RequestPatchExplainStatus,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchEvaluation {
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub applicability: RequestPatchApplicability,
    pub applicability_violations: Vec<ChannelParameterViolation>,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub layers: Vec<RequestPatchLayerState>,
    pub effective_rules: Vec<ResolvedRequestPatch>,
    pub explain: Vec<RequestPatchExplainEntry>,
    pub conflicts: Vec<RequestPatchConflict>,
    pub has_conflicts: bool,
    pub exposed_in_models: bool,
    pub executable: bool,
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone)]
struct SelectedLayer<'a> {
    origin: RequestPatchVariantOrigin,
    variant: Option<&'a CatalogRequestPatchVariant>,
    active: bool,
    status: RequestPatchExplainStatus,
    reason: Option<String>,
}

fn select_variant<'a>(
    variants: &'a [CatalogRequestPatchVariant],
    provider_id: i64,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<&str>,
) -> Option<&'a CatalogRequestPatchVariant> {
    variants
        .iter()
        .filter(|variant| {
            variant.provider_id == provider_id
                && variant.request_contract == request_contract
                && variant.model_id == model_id
                && variant.suffix.as_deref() == suffix
        })
        .min_by_key(|variant| variant.id)
}

pub fn resolve_request_patch_suffix_identity(
    provider_variant: Option<RequestPatchSuffixLayerIdentity>,
    model_variant: Option<RequestPatchSuffixLayerIdentity>,
) -> RequestPatchSuffixIdentity {
    match model_variant {
        Some(variant) if variant.enabled => RequestPatchSuffixIdentity::Model {
            variant_id: variant.variant_id,
        },
        Some(variant) => RequestPatchSuffixIdentity::ModelTombstone {
            variant_id: variant.variant_id,
        },
        None => match provider_variant {
            Some(variant) if variant.enabled => RequestPatchSuffixIdentity::Provider {
                variant_id: variant.variant_id,
            },
            _ => RequestPatchSuffixIdentity::Absent,
        },
    }
}

/// Reservation is not execution: disabled roots and model tombstones keep names.
pub fn resolve_request_patch_suffix_reservation(
    provider_variant: Option<RequestPatchSuffixLayerIdentity>,
    model_variant: Option<RequestPatchSuffixLayerIdentity>,
) -> RequestPatchSuffixIdentity {
    match model_variant {
        Some(v) if v.enabled => RequestPatchSuffixIdentity::Model {
            variant_id: v.variant_id,
        },
        Some(v) => RequestPatchSuffixIdentity::ModelTombstone {
            variant_id: v.variant_id,
        },
        None => provider_variant.map_or(RequestPatchSuffixIdentity::Absent, |v| {
            RequestPatchSuffixIdentity::Provider {
                variant_id: v.variant_id,
            }
        }),
    }
}

fn layer_state(layer: &SelectedLayer<'_>) -> RequestPatchLayerState {
    RequestPatchLayerState {
        origin: layer.origin.clone(),
        variant_id: layer.variant.map(|variant| variant.id),
        version_id: layer.variant.map(|variant| variant.version_id),
        enabled: layer.variant.is_some_and(|variant| variant.enabled),
        applicability: RequestPatchApplicability::Applicable,
        applicability_violations: Vec::new(),
        rule_count: layer.variant.map_or(0, |variant| variant.rules.len()),
        expose_in_models: layer
            .variant
            .is_some_and(|variant| variant.expose_in_models),
        status: layer.status.clone(),
        reason: layer.reason.clone(),
    }
}

fn add_conflict(
    conflicts: &mut Vec<RequestPatchConflict>,
    lower: (&CatalogRequestPatchRule, &RequestPatchVariantOrigin),
    higher: (&CatalogRequestPatchRule, &RequestPatchVariantOrigin),
    target_relation: RequestPatchTargetRelation,
) {
    conflicts.push(RequestPatchConflict {
        lower_priority_variant_id: lower.0.variant_id,
        lower_priority_version_id: lower.0.version_id,
        lower_priority_rule_ordinal: lower.0.ordinal,
        higher_priority_variant_id: higher.0.variant_id,
        higher_priority_version_id: higher.0.version_id,
        higher_priority_rule_ordinal: higher.0.ordinal,
        lower_priority_origin: lower.1.clone(),
        higher_priority_origin: higher.1.clone(),
        placement: RequestPatchPlacement::Body,
        lower_priority_target: lower.0.target.clone(),
        higher_priority_target: higher.0.target.clone(),
        target_relation,
        reason: format!(
            "{} BODY target '{}' conflicts with higher-priority {} BODY target '{}'",
            lower.0.variant_id, lower.0.target, higher.0.variant_id, higher.0.target
        ),
    });
}

/// Resolve the only supported Request Patch contract.
///
/// The input is an immutable catalog snapshot. Resolution is deliberately pure so
/// Manager Preview, Explain, `/models`, and execution all share the same four-layer
/// state machine and fail-closed conflict behavior.
pub fn evaluate_request_patch_variants(
    variants: &[CatalogRequestPatchVariant],
    provider_id: i64,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<&str>,
) -> RequestPatchEvaluation {
    let mut scopes = std::collections::BTreeSet::new();
    let duplicate_scope = variants
        .iter()
        .filter(|v| {
            v.provider_id == provider_id
                && v.request_contract == request_contract
                && (v.model_id.is_none() || v.model_id == model_id)
                && (v.suffix.is_none() || v.suffix.as_deref() == suffix)
        })
        .any(|v| !scopes.insert((v.model_id, v.suffix.as_deref())));
    let provider_base = SelectedLayer {
        origin: RequestPatchVariantOrigin::ProviderBase,
        variant: select_variant(variants, provider_id, request_contract, None, None),
        active: false,
        status: RequestPatchExplainStatus::Dormant,
        reason: Some("Variant is not configured".to_string()),
    };
    let model_base = SelectedLayer {
        origin: RequestPatchVariantOrigin::ModelBase,
        variant: model_id.and_then(|model_id| {
            select_variant(
                variants,
                provider_id,
                request_contract,
                Some(model_id),
                None,
            )
        }),
        active: false,
        status: RequestPatchExplainStatus::Dormant,
        reason: Some("Variant is not configured".to_string()),
    };

    let mut selected_layers = vec![provider_base, model_base];
    if let Some(suffix) = suffix {
        let provider_suffix = SelectedLayer {
            origin: RequestPatchVariantOrigin::ProviderSuffix,
            variant: select_variant(variants, provider_id, request_contract, None, Some(suffix)),
            active: false,
            status: RequestPatchExplainStatus::Dormant,
            reason: Some("Variant is not configured".to_string()),
        };
        let model_suffix = SelectedLayer {
            origin: RequestPatchVariantOrigin::ModelSuffix,
            variant: model_id.and_then(|model_id| {
                select_variant(
                    variants,
                    provider_id,
                    request_contract,
                    Some(model_id),
                    Some(suffix),
                )
            }),
            active: false,
            status: RequestPatchExplainStatus::Dormant,
            reason: Some("Variant is not configured".to_string()),
        };
        selected_layers.push(provider_suffix);
        selected_layers.push(model_suffix);
    }

    for layer in &mut selected_layers[..2] {
        layer.active = layer.variant.is_some_and(|variant| variant.enabled);
        if layer.variant.is_none() {
            layer.status = RequestPatchExplainStatus::Dormant;
            layer.reason = Some("Variant is not configured".to_string());
        } else if layer.variant.is_some_and(|variant| !variant.enabled) {
            layer.status = RequestPatchExplainStatus::Dormant;
            layer.reason = Some("disabled base Variant is skipped".to_string());
        } else {
            layer.status = RequestPatchExplainStatus::Effective;
            layer.reason = None;
        }
    }

    if suffix.is_some() {
        let provider_suffix_index = 2;
        let model_suffix_index = 3;
        let model_tombstone = matches!(
            resolve_request_patch_suffix_identity(
                selected_layers[provider_suffix_index]
                    .variant
                    .map(RequestPatchSuffixLayerIdentity::from),
                selected_layers[model_suffix_index]
                    .variant
                    .map(RequestPatchSuffixLayerIdentity::from),
            ),
            RequestPatchSuffixIdentity::ModelTombstone { .. }
        );

        if model_tombstone {
            selected_layers[provider_suffix_index].active = false;
            selected_layers[provider_suffix_index].status = RequestPatchExplainStatus::Masked;
            selected_layers[provider_suffix_index].reason =
                Some("model suffix tombstone masks the Provider suffix".to_string());
            selected_layers[model_suffix_index].status = RequestPatchExplainStatus::Masked;
            selected_layers[model_suffix_index].reason =
                Some("disabled Model suffix Variant is a tombstone".to_string());
        } else {
            for index in [provider_suffix_index, model_suffix_index] {
                selected_layers[index].active = selected_layers[index]
                    .variant
                    .is_some_and(|variant| variant.enabled);
                if selected_layers[index]
                    .variant
                    .is_some_and(|variant| !variant.enabled)
                {
                    selected_layers[index].status = RequestPatchExplainStatus::Dormant;
                    selected_layers[index].reason =
                        Some("disabled suffix Variant is skipped".to_string());
                } else if selected_layers[index].variant.is_none() {
                    selected_layers[index].status = RequestPatchExplainStatus::Dormant;
                    selected_layers[index].reason = Some("Variant is not configured".to_string());
                } else {
                    selected_layers[index].status = RequestPatchExplainStatus::Effective;
                    selected_layers[index].reason = None;
                }
            }
        }
    }

    let mut candidates: Vec<(&CatalogRequestPatchRule, RequestPatchVariantOrigin, usize)> =
        Vec::new();
    for (layer_index, layer) in selected_layers.iter().enumerate() {
        if !layer.active {
            continue;
        }
        if let Some(variant) = layer.variant {
            candidates.extend(
                variant
                    .rules
                    .iter()
                    .map(|rule| (rule, layer.origin.clone(), layer_index)),
            );
        }
    }
    candidates.sort_by(stable_candidate_order);

    let mut winners: Vec<(&CatalogRequestPatchRule, RequestPatchVariantOrigin, usize)> = Vec::new();
    let mut overridden_by: std::collections::BTreeMap<
        RequestPatchRuleIdentity,
        RequestPatchRuleIdentity,
    > = std::collections::BTreeMap::new();
    let mut conflict_ids: std::collections::BTreeMap<
        RequestPatchRuleIdentity,
        Vec<RequestPatchRuleIdentity>,
    > = std::collections::BTreeMap::new();
    let mut conflicts = Vec::new();

    for candidate in candidates {
        let mut retained = Vec::with_capacity(winners.len());
        for existing in winners {
            let body_targets_conflict = existing.0.placement == RequestPatchPlacement::Body
                && candidate.0.placement == RequestPatchPlacement::Body
                && body_target_relation(&existing.0.target, &candidate.0.target)
                    .is_some_and(|relation| relation != RequestPatchTargetRelation::Equal);
            if body_targets_conflict {
                let (lower, higher) = if existing.2 <= candidate.2 {
                    ((existing.0, &existing.1), (candidate.0, &candidate.1))
                } else {
                    ((candidate.0, &candidate.1), (existing.0, &existing.1))
                };
                let target_relation = body_target_relation(&lower.0.target, &higher.0.target)
                    .expect("conflicting BODY targets must have a typed relation");
                add_conflict(&mut conflicts, lower, higher, target_relation);
                let existing_identity = RequestPatchRuleIdentity {
                    variant_id: existing.0.variant_id,
                    version_id: existing.0.version_id,
                    rule_ordinal: existing.0.ordinal,
                };
                let candidate_identity = RequestPatchRuleIdentity {
                    variant_id: candidate.0.variant_id,
                    version_id: candidate.0.version_id,
                    rule_ordinal: candidate.0.ordinal,
                };
                conflict_ids
                    .entry(existing_identity)
                    .or_default()
                    .push(candidate_identity);
                conflict_ids
                    .entry(candidate_identity)
                    .or_default()
                    .push(existing_identity);
                retained.push(existing);
                continue;
            }

            if existing.0.placement == candidate.0.placement
                && normalized_target(existing.0) == normalized_target(candidate.0)
            {
                overridden_by.insert(
                    RequestPatchRuleIdentity {
                        variant_id: existing.0.variant_id,
                        version_id: existing.0.version_id,
                        rule_ordinal: existing.0.ordinal,
                    },
                    RequestPatchRuleIdentity {
                        variant_id: candidate.0.variant_id,
                        version_id: candidate.0.version_id,
                        rule_ordinal: candidate.0.ordinal,
                    },
                );
                continue;
            }
            retained.push(existing);
        }
        retained.push(candidate);
        winners = retained;
    }

    conflicts.sort_by(|left, right| {
        left.lower_priority_target
            .cmp(&right.lower_priority_target)
            .then_with(|| {
                left.higher_priority_target
                    .cmp(&right.higher_priority_target)
            })
            .then_with(|| {
                left.lower_priority_variant_id
                    .cmp(&right.lower_priority_variant_id)
            })
            .then_with(|| {
                left.lower_priority_version_id
                    .cmp(&right.lower_priority_version_id)
            })
            .then_with(|| {
                left.lower_priority_rule_ordinal
                    .cmp(&right.lower_priority_rule_ordinal)
            })
            .then_with(|| {
                left.higher_priority_version_id
                    .cmp(&right.higher_priority_version_id)
            })
            .then_with(|| {
                left.higher_priority_rule_ordinal
                    .cmp(&right.higher_priority_rule_ordinal)
            })
    });

    let effective_rules = winners
        .iter()
        .map(|(rule, origin, _)| ResolvedRequestPatch {
            placement: rule.placement,
            target: rule.target.clone(),
            operation: rule.operation,
            value_json: rule.value_json.clone(),
            source_variant_id: rule.variant_id,
            source_version_id: rule.version_id,
            source_rule_ordinal: rule.ordinal,
            source_origin: origin.clone(),
            overridden_rules: overridden_by
                .iter()
                .filter_map(|(lower, higher)| {
                    (*higher
                        == RequestPatchRuleIdentity {
                            variant_id: rule.variant_id,
                            version_id: rule.version_id,
                            rule_ordinal: rule.ordinal,
                        })
                    .then_some(*lower)
                })
                .collect(),
            description: rule.description.clone(),
        })
        .collect::<Vec<_>>();
    let mut effective_rules = effective_rules;
    effective_rules.sort_by(stable_effective_order);

    let mut explain = Vec::new();
    let mut all_rules = selected_layers
        .iter()
        .filter_map(|layer| layer.variant.map(|variant| (variant, layer)))
        .flat_map(|(variant, layer)| {
            variant
                .rules
                .iter()
                .map(move |rule| (rule, layer.origin.clone()))
        })
        .collect::<Vec<_>>();
    all_rules.sort_by(|left, right| stable_rule_order(left.0, right.0));
    for (rule, origin) in all_rules {
        let selected_layer = selected_layers
            .iter()
            .find(|layer| layer.origin == origin && layer.variant.is_some());
        let identity = RequestPatchRuleIdentity {
            variant_id: rule.variant_id,
            version_id: rule.version_id,
            rule_ordinal: rule.ordinal,
        };
        let conflict_with_rules = conflict_ids.get(&identity).cloned().unwrap_or_default();
        let (status, effective_rule, message) = if selected_layer.is_some_and(|layer| !layer.active)
        {
            let layer = selected_layer.expect("selected layer should exist");
            (layer.status.clone(), None, layer.reason.clone())
        } else if !conflict_with_rules.is_empty() {
            (
                RequestPatchExplainStatus::Conflicted,
                None,
                Some("BODY target has an ancestor/descendant conflict".to_string()),
            )
        } else if let Some(effective_rule) = overridden_by.get(&identity) {
            (
                RequestPatchExplainStatus::Overridden,
                Some(*effective_rule),
                Some(format!(
                    "overridden by higher-priority Rule {}:{}",
                    effective_rule.version_id, effective_rule.rule_ordinal
                )),
            )
        } else {
            (RequestPatchExplainStatus::Effective, Some(identity), None)
        };
        explain.push(RequestPatchExplainEntry {
            rule: rule.clone(),
            origin,
            status,
            effective_rule,
            conflict_with_rules,
            message,
        });
    }

    for layer in &mut selected_layers {
        if !layer.active {
            continue;
        }
        let Some(variant) = layer.variant else {
            continue;
        };
        if variant.rules.is_empty() {
            layer.status = RequestPatchExplainStatus::Dormant;
            layer.reason = Some("enabled Variant has no Rules".to_string());
            continue;
        }
        let has_conflicted_rule = variant.rules.iter().any(|rule| {
            conflict_ids.contains_key(&RequestPatchRuleIdentity {
                variant_id: rule.variant_id,
                version_id: rule.version_id,
                rule_ordinal: rule.ordinal,
            })
        });
        if has_conflicted_rule {
            layer.status = RequestPatchExplainStatus::Conflicted;
            layer.reason = Some("one or more Rules have a BODY ancestor conflict".to_string());
        } else if variant.rules.iter().all(|rule| {
            overridden_by.contains_key(&RequestPatchRuleIdentity {
                variant_id: rule.variant_id,
                version_id: rule.version_id,
                rule_ordinal: rule.ordinal,
            })
        }) {
            layer.status = RequestPatchExplainStatus::Overridden;
            layer.reason = Some("all Rules are overridden by a higher-priority layer".to_string());
        }
    }

    let layers = selected_layers.iter().map(layer_state).collect::<Vec<_>>();
    let has_conflicts = !conflicts.is_empty();
    let suffix_has_effective_rules = suffix.is_none()
        || effective_rules.iter().any(|rule| {
            matches!(
                rule.source_origin,
                RequestPatchVariantOrigin::ProviderSuffix | RequestPatchVariantOrigin::ModelSuffix
            )
        });
    let masked = suffix.is_some()
        && selected_layers[3]
            .variant
            .is_some_and(|variant| !variant.enabled);
    let model_suffix_requires_provider_rules = suffix.is_some()
        && selected_layers[3]
            .variant
            .is_some_and(|variant| variant.enabled && variant.rules.is_empty())
        && !selected_layers[2]
            .variant
            .is_some_and(|variant| variant.enabled && !variant.rules.is_empty());
    let provider_suffix_is_empty = suffix.is_some()
        && selected_layers[2]
            .variant
            .is_some_and(|variant| variant.enabled && variant.rules.is_empty());
    let enabled_base_is_empty = selected_layers[..2].iter().any(|layer| {
        layer.active
            && layer
                .variant
                .is_some_and(|variant| variant.rules.is_empty())
    });
    let executable = !duplicate_scope
        && request_contract.accepts_patch()
        && !has_conflicts
        && suffix_has_effective_rules
        && !masked
        && !model_suffix_requires_provider_rules
        && !provider_suffix_is_empty
        && !enabled_base_is_empty;
    let exposed_in_models = suffix.is_some_and(|_| {
        if masked {
            return false;
        }
        selected_layers[3]
            .variant
            .filter(|variant| variant.enabled)
            .or_else(|| selected_layers[2].variant.filter(|variant| variant.enabled))
            .is_some_and(|variant| variant.expose_in_models)
    });
    let failure_reason = if duplicate_scope {
        Some("multiple Request Patch variants own the same instance/request-contract/model/suffix scope".into())
    } else if !request_contract.accepts_patch() {
        Some("utility request contracts do not accept Request Patch".to_string())
    } else if has_conflicts {
        Some("request patch BODY targets have an ancestor/descendant conflict".to_string())
    } else if masked {
        Some("Model suffix Variant is disabled and masks the Provider suffix".to_string())
    } else if model_suffix_requires_provider_rules {
        Some(
            "enabled Model suffix Variant has no Rules and no enabled Provider suffix Rules"
                .to_string(),
        )
    } else if provider_suffix_is_empty {
        Some("enabled Provider suffix Variant has no Rules".to_string())
    } else if enabled_base_is_empty {
        Some("enabled base Variant has no Rules".to_string())
    } else if suffix.is_some() && !suffix_has_effective_rules {
        Some("suffix has no effective Request Patch Rules".to_string())
    } else {
        None
    };

    RequestPatchEvaluation {
        provider_id,
        request_contract,
        applicability_violations: Vec::new(),
        applicability: if duplicate_scope {
            RequestPatchApplicability::DuplicateScope
        } else if request_contract.accepts_patch() {
            RequestPatchApplicability::Applicable
        } else {
            RequestPatchApplicability::UnsupportedRequestContract
        },
        model_id,
        suffix: suffix.map(str::to_string),
        layers,
        effective_rules,
        explain,
        conflicts,
        has_conflicts,
        exposed_in_models,
        executable,
        failure_reason,
    }
}

/// The channel changes derived applicability only; configuration stays immutable.
pub fn evaluate_request_patch_variants_for_channel(
    variants: &[CatalogRequestPatchVariant],
    provider_id: i64,
    channel_type: ChannelType,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<&str>,
) -> RequestPatchEvaluation {
    let mut evaluation =
        evaluate_request_patch_variants(variants, provider_id, request_contract, model_id, suffix);
    let applicability = request_patch_contract_applicability(channel_type, request_contract);
    if applicability != RequestPatchApplicability::Applicable {
        evaluation.applicability = applicability;
        evaluation.executable = false;
        evaluation.exposed_in_models = false;
        evaluation.failure_reason =
            Some("Request Patch request contract is not applicable to this channel".into());
        for layer in &mut evaluation.layers {
            layer.applicability = applicability;
        }
    } else {
        for layer in &mut evaluation.layers {
            let variant = variants.iter().find(|v| {
                v.provider_id == provider_id
                    && v.request_contract == request_contract
                    && Some(v.id) == layer.variant_id
                    && Some(v.version_id) == layer.version_id
            });
            if let Some(variant) = variant {
                layer.applicability_violations = variant.parameter_violations(channel_type);
                if !layer.applicability_violations.is_empty() {
                    layer.applicability = RequestPatchApplicability::InvalidRules;
                    if layer.enabled && layer.status != RequestPatchExplainStatus::Masked {
                        evaluation
                            .applicability_violations
                            .extend(layer.applicability_violations.iter().copied());
                    }
                }
            }
        }
        if !evaluation.applicability_violations.is_empty() {
            evaluation.applicability = RequestPatchApplicability::InvalidRules;
            evaluation.executable = false;
            evaluation.exposed_in_models = false;
            evaluation.failure_reason =
                Some("Request Patch violates a known channel parameter constraint".into());
        }
    }
    evaluation
}

#[cfg(test)]
mod tests;
