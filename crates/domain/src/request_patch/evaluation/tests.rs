use super::*;
use crate::channel::ApiRequestContractId;
use crate::channel::ChannelType;

#[test]
fn nested_known_controls_and_malformed_or_oversized_rules_cannot_bypass_applicability() {
    use crate::channel::ChannelParameterRuleId as R;
    let mut bias = rule(11, 1, RequestPatchPlacement::Body, "/logit_bias/42");
    bias.value_json = Some("5".into());
    let mut variant = variant(1, None, None, true, false, vec![bias]);
    assert_eq!(
        variant.parameter_violations(ChannelType::Gemini)[0].rule_id,
        R::GeminiOpenaiTokenBiasUnsupported
    );
    variant.rules[0].target = "/temperature/units".into();
    assert_eq!(
        variant.parameter_violations(ChannelType::Openai)[0].rule_id,
        R::KnownParameterShape
    );
    variant.rules[0].target = "/private_extension".into();
    variant.rules[0].value_json = Some("{".into());
    assert_eq!(
        variant.parameter_violations(ChannelType::Openai)[0].rule_id,
        R::InvalidRuleJson
    );
    variant.rules = vec![variant.rules[0].clone(); crate::payload::MAX_REQUEST_PATCH_RULES + 1];
    let violations = variant.parameter_violations(ChannelType::Openai);
    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].rule_id, R::RuleBudget);
}

#[test]
fn known_channel_restriction_rejects_without_mutating_rules_or_reselecting_contract() {
    let mut bias = rule(13, 3, RequestPatchPlacement::Body, "/logit_bias");
    bias.value_json = Some("{\"42\":5}".into());
    let variants = [variant(3, None, Some("biased"), true, true, vec![bias])];
    let bytes = serde_json::to_vec(&variants).unwrap();
    let evaluate = |channel| {
        evaluate_request_patch_variants_for_channel(
            &variants,
            10,
            channel,
            ApiRequestContractId::ChatCompletions,
            Some(20),
            Some("biased"),
        )
    };
    assert!(evaluate(ChannelType::Openai).executable);
    let rejected = evaluate(ChannelType::Gemini);
    assert!(!rejected.executable);
    assert_eq!(
        rejected.applicability,
        RequestPatchApplicability::InvalidRules
    );
    assert_eq!(
        rejected.applicability_violations[0].rule_id,
        crate::channel::ChannelParameterRuleId::GeminiOpenaiTokenBiasUnsupported
    );
    assert!(rejected.layers.iter().any(
        |layer| layer.enabled && layer.applicability == RequestPatchApplicability::InvalidRules
    ));
    assert!(evaluate(ChannelType::Openai).executable);
    assert_eq!(serde_json::to_vec(&variants).unwrap(), bytes);
}

#[test]
fn dormant_invalid_rules_have_derived_reasons_but_do_not_disable_valid_execution() {
    let mut invalid = rule(11, 1, RequestPatchPlacement::Body, "/temperature");
    invalid.value_json = Some("999".into());
    let disabled = variant(1, None, None, false, false, vec![invalid]);
    let result = evaluate_request_patch_variants_for_channel(
        &[disabled],
        10,
        ChannelType::Openai,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        None,
    );
    assert!(result.executable);
    assert!(!result.layers[0].enabled);
    assert_eq!(
        result.layers[0].applicability,
        RequestPatchApplicability::InvalidRules
    );
    assert_eq!(
        result.layers[0].applicability_violations[0].target,
        "/temperature"
    );
    assert!(result.applicability_violations.is_empty());
}

#[test]
fn instance_and_request_contract_scopes_never_share_rules() {
    let first = variant(
        1,
        None,
        None,
        true,
        false,
        vec![rule(11, 1, RequestPatchPlacement::Header, "x-marker")],
    );
    let mut second = first.clone();
    second.id = 2;
    second.version_id = 22;
    second.request_contract = ApiRequestContractId::Responses;
    second.rules = vec![rule(22, 2, RequestPatchPlacement::Header, "x-marker")];
    let mut other_instance = first.clone();
    other_instance.id = 3;
    other_instance.provider_id = 99;
    other_instance.rules = vec![rule(33, 3, RequestPatchPlacement::Header, "x-marker")];
    let variants = [first, second, other_instance];
    for (provider_id, contract, version) in [
        (10, ApiRequestContractId::ChatCompletions, 11),
        (10, ApiRequestContractId::Responses, 22),
        (99, ApiRequestContractId::ChatCompletions, 33),
    ] {
        let result =
            evaluate_request_patch_variants(&variants, provider_id, contract, Some(20), None);
        assert!(result.executable);
        assert_eq!(result.effective_rules.len(), 1);
        assert_eq!(result.effective_rules[0].source_version_id, version);
    }
}

#[test]
fn channel_switch_changes_applicability_not_patch_bytes_versions_or_enabled() {
    let variants = [
        variant(
            3,
            None,
            Some("fast"),
            true,
            true,
            vec![rule(13, 3, RequestPatchPlacement::Header, "x-feature")],
        ),
        variant(4, Some(21), Some("fast"), false, false, vec![]),
    ];
    let bytes = serde_json::to_vec(&variants).unwrap();
    let before = variants.clone();
    let evaluate = |channel| {
        evaluate_request_patch_variants_for_channel(
            &variants,
            10,
            channel,
            ApiRequestContractId::ChatCompletions,
            Some(20),
            Some("fast"),
        )
    };
    let openai = evaluate(ChannelType::Openai);
    assert!(openai.executable);
    let unsupported = evaluate(ChannelType::Anthropic);
    assert!(!unsupported.executable);
    assert!(!unsupported.exposed_in_models);
    assert_eq!(
        unsupported.applicability,
        RequestPatchApplicability::UnsupportedRequestContract
    );
    assert!(unsupported.layers.iter().any(|layer| layer.enabled
        && layer.applicability == RequestPatchApplicability::UnsupportedRequestContract));
    let compatible = evaluate(ChannelType::Gemini);
    assert!(compatible.executable);
    assert_eq!(compatible.effective_rules, openai.effective_rules);
    let back = evaluate(ChannelType::Openai);
    assert_eq!(back.effective_rules, openai.effective_rules);
    assert_eq!(variants, before);
    assert_eq!(serde_json::to_vec(&variants).unwrap(), bytes);
    let tombstone = evaluate_request_patch_variants_for_channel(
        &variants,
        10,
        ChannelType::Openai,
        ApiRequestContractId::ChatCompletions,
        Some(21),
        Some("fast"),
    );
    assert!(!tombstone.executable);
    assert!(tombstone.layers.iter().any(|layer| layer.origin
        == RequestPatchVariantOrigin::ModelSuffix
        && !layer.enabled
        && layer.status == RequestPatchExplainStatus::Masked));
}

#[test]
fn explicit_suffix_cannot_fall_back_to_base_or_another_contract() {
    let base = variant(
        1,
        None,
        None,
        true,
        false,
        vec![rule(11, 1, RequestPatchPlacement::Header, "x-base")],
    );
    let mut foreign = variant(
        3,
        None,
        Some("fast"),
        true,
        true,
        vec![rule(33, 3, RequestPatchPlacement::Header, "x-suffix")],
    );
    foreign.request_contract = ApiRequestContractId::Responses;
    let result = evaluate_request_patch_variants(
        &[base, foreign],
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(!result.executable);
    assert!(result.failure_reason.is_some());
    assert!(
        result
            .effective_rules
            .iter()
            .all(|rule| rule.source_origin == RequestPatchVariantOrigin::ProviderBase)
    );
}

#[test]
fn duplicate_scope_fails_closed_instead_of_selecting_lowest_id() {
    let first = variant(
        1,
        None,
        None,
        true,
        false,
        vec![rule(11, 1, RequestPatchPlacement::Header, "x-first")],
    );
    let mut duplicate = first.clone();
    duplicate.id = 99;
    for variants in [[first.clone(), duplicate.clone()], [duplicate, first]] {
        let result = evaluate_request_patch_variants(
            &variants,
            10,
            ApiRequestContractId::ChatCompletions,
            Some(20),
            None,
        );
        assert!(!result.executable);
        assert_eq!(
            result.applicability,
            RequestPatchApplicability::DuplicateScope
        );
        assert!(
            result
                .failure_reason
                .as_deref()
                .unwrap()
                .contains("same instance")
        );
    }
}
use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

fn variant(
    id: i64,
    model_id: Option<i64>,
    suffix: Option<&str>,
    enabled: bool,
    expose_in_models: bool,
    rules: Vec<CatalogRequestPatchRule>,
) -> CatalogRequestPatchVariant {
    let version_id = rules.first().map_or(id * 10, |rule| rule.version_id);
    CatalogRequestPatchVariant {
        id,
        version_id,
        provider_id: 10,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id,
        suffix: suffix.map(str::to_string),
        enabled,
        expose_in_models,
        rules,
    }
}

fn rule(
    id: i64,
    variant_id: i64,
    placement: RequestPatchPlacement,
    target: &str,
) -> CatalogRequestPatchRule {
    CatalogRequestPatchRule {
        variant_id,
        version_id: id,
        ordinal: 1,
        placement,
        target: target.to_string(),
        operation: RequestPatchOperation::Set,
        value_json: Some(id.to_string()),
        description: None,
        created_at: id,
        updated_at: id,
    }
}

#[test]
fn four_layers_merge_with_highest_exact_target_winning() {
    let variants = vec![
        variant(
            1,
            None,
            None,
            true,
            false,
            vec![rule(11, 1, RequestPatchPlacement::Header, "X-Test")],
        ),
        variant(
            2,
            Some(20),
            None,
            true,
            false,
            vec![rule(12, 2, RequestPatchPlacement::Header, "x-test")],
        ),
        variant(
            3,
            None,
            Some("fast"),
            true,
            true,
            vec![rule(13, 3, RequestPatchPlacement::Query, "temperature")],
        ),
        variant(
            4,
            Some(20),
            Some("fast"),
            true,
            false,
            vec![rule(14, 4, RequestPatchPlacement::Body, "/metadata/fast")],
        ),
    ];

    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(result.executable);
    assert!(result.exposed_in_models == false);
    assert_eq!(result.effective_rules.len(), 3);
    assert!(result.explain.iter().any(|entry| {
        entry.rule.version_id == 11 && entry.status == RequestPatchExplainStatus::Overridden
    }));
    assert_eq!(result.effective_rules[0].source_version_id, 12);
    assert_eq!(result.effective_rules[0].source_rule_ordinal, 1);
}

#[test]
fn disabled_model_suffix_masks_source_suffix_and_allows_zero_rules() {
    let variants = vec![
        variant(
            3,
            None,
            Some("fast"),
            true,
            true,
            vec![rule(13, 3, RequestPatchPlacement::Query, "temperature")],
        ),
        variant(4, Some(20), Some("fast"), false, false, vec![]),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(!result.executable);
    assert!(!result.exposed_in_models);
    assert!(result.layers.iter().any(|layer| {
        layer.origin == RequestPatchVariantOrigin::ProviderSuffix
            && layer.status == RequestPatchExplainStatus::Masked
    }));
}

#[test]
fn body_ancestor_conflict_fails_closed_in_both_directions() {
    let variants = vec![
        variant(
            1,
            None,
            None,
            true,
            false,
            vec![rule(11, 1, RequestPatchPlacement::Body, "/options")],
        ),
        variant(
            2,
            Some(20),
            None,
            true,
            false,
            vec![rule(
                12,
                2,
                RequestPatchPlacement::Body,
                "/options/temperature",
            )],
        ),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        None,
    );
    assert!(result.has_conflicts);
    assert!(!result.executable);
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(result.conflicts[0].lower_priority_variant_id, 1);
    assert_eq!(result.conflicts[0].lower_priority_version_id, 11);
    assert_eq!(result.conflicts[0].lower_priority_rule_ordinal, 1);
    assert_eq!(result.conflicts[0].higher_priority_variant_id, 2);
    assert_eq!(result.conflicts[0].higher_priority_version_id, 12);
    assert_eq!(result.conflicts[0].higher_priority_rule_ordinal, 1);
    assert_eq!(
        result.conflicts[0].target_relation,
        RequestPatchTargetRelation::LowerAncestorOfHigher
    );
    assert!(
        result
            .explain
            .iter()
            .all(|entry| { entry.status == RequestPatchExplainStatus::Conflicted })
    );
}

#[test]
fn source_suffix_is_used_when_model_suffix_is_absent() {
    let variants = vec![variant(
        3,
        None,
        Some("fast"),
        true,
        true,
        vec![rule(13, 3, RequestPatchPlacement::Query, "temperature")],
    )];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(result.executable);
    assert!(result.exposed_in_models);
    assert_eq!(result.effective_rules[0].source_variant_id, 3);
}

#[test]
fn exact_override_uses_layer_priority_even_when_rule_ids_sort_oppositely() {
    let variants = vec![
        variant(
            100,
            None,
            None,
            true,
            false,
            vec![rule(900, 100, RequestPatchPlacement::Header, "x-test")],
        ),
        variant(
            1,
            Some(20),
            None,
            true,
            false,
            vec![rule(2, 1, RequestPatchPlacement::Header, "X-Test")],
        ),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        None,
    );
    assert!(result.executable);
    assert_eq!(result.effective_rules.len(), 1);
    assert_eq!(result.effective_rules[0].source_version_id, 2);
    assert!(result.explain.iter().any(|entry| {
        entry.rule.version_id == 900 && entry.status == RequestPatchExplainStatus::Overridden
    }));
    assert_eq!(
        result.layers[0].status,
        RequestPatchExplainStatus::Overridden
    );
}

#[test]
fn disabled_source_suffix_can_be_replaced_by_enabled_model_suffix() {
    let variants = vec![
        variant(
            30,
            None,
            Some("tools"),
            false,
            true,
            vec![rule(301, 30, RequestPatchPlacement::Query, "mode")],
        ),
        variant(
            31,
            Some(20),
            Some("tools"),
            true,
            true,
            vec![rule(311, 31, RequestPatchPlacement::Query, "mode")],
        ),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("tools"),
    );
    assert!(result.executable);
    assert_eq!(result.effective_rules[0].source_version_id, 311);
    assert_eq!(result.layers[0].status, RequestPatchExplainStatus::Dormant);
    assert!(result.exposed_in_models);
}

#[test]
fn empty_model_suffix_inherits_only_from_an_enabled_source_suffix() {
    let source = variant(
        40,
        None,
        Some("fast"),
        true,
        true,
        vec![rule(401, 40, RequestPatchPlacement::Body, "/options/temp")],
    );
    let model = variant(41, Some(20), Some("fast"), true, false, vec![]);
    let inherited = evaluate_request_patch_variants(
        &[source.clone(), model.clone()],
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(inherited.executable);
    assert_eq!(inherited.effective_rules[0].source_version_id, 401);
    assert!(inherited.exposed_in_models == false);

    let no_source = evaluate_request_patch_variants(
        &[model],
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(!no_source.executable);
    assert_eq!(
        no_source.failure_reason.as_deref(),
        Some("enabled Model suffix Variant has no Rules and no enabled Provider suffix Rules")
    );
}

#[test]
fn source_suffix_with_zero_rules_fails_closed_even_when_model_has_rules() {
    let variants = vec![
        variant(50, None, Some("fast"), true, true, vec![]),
        variant(
            51,
            Some(20),
            Some("fast"),
            true,
            false,
            vec![rule(511, 51, RequestPatchPlacement::Body, "/options/temp")],
        ),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(!result.executable);
    assert_eq!(
        result.failure_reason.as_deref(),
        Some("enabled Provider suffix Variant has no Rules")
    );
    let source_suffix = result
        .layers
        .iter()
        .find(|layer| layer.origin == RequestPatchVariantOrigin::ProviderSuffix)
        .expect("configured Provider suffix layer should exist");
    assert!(source_suffix.enabled);
    assert_eq!(source_suffix.rule_count, 0);
    assert_eq!(source_suffix.status, RequestPatchExplainStatus::Dormant);
}

#[test]
fn model_tombstone_masks_source_and_removes_exposure() {
    let variants = vec![
        variant(
            60,
            None,
            Some("fast"),
            true,
            true,
            vec![rule(601, 60, RequestPatchPlacement::Query, "mode")],
        ),
        variant(61, Some(20), Some("fast"), false, false, vec![]),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(!result.executable);
    assert!(!result.exposed_in_models);
    assert_eq!(result.effective_rules.len(), 0);
    assert!(
        result
            .explain
            .iter()
            .all(|entry| { entry.status == RequestPatchExplainStatus::Masked })
    );
}

#[test]
fn absent_suffix_is_not_executable_and_base_request_remains_valid() {
    let variants = vec![variant(
        70,
        None,
        Some("disabled"),
        false,
        true,
        vec![rule(701, 70, RequestPatchPlacement::Query, "mode")],
    )];
    let suffix = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("disabled"),
    );
    assert!(!suffix.executable);
    assert!(!suffix.exposed_in_models);
    assert!(suffix.failure_reason.is_some());

    let base = evaluate_request_patch_variants(
        &[],
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        None,
    );
    assert!(base.executable);
    assert!(base.effective_rules.is_empty());
    assert!(
        base.layers
            .iter()
            .all(|layer| { layer.status == RequestPatchExplainStatus::Dormant })
    );
}

#[test]
fn body_conflict_is_symmetric_for_parent_direction() {
    let variants = vec![
        variant(
            80,
            None,
            None,
            true,
            false,
            vec![rule(801, 80, RequestPatchPlacement::Body, "/options/temp")],
        ),
        variant(
            81,
            Some(20),
            None,
            true,
            false,
            vec![rule(811, 81, RequestPatchPlacement::Body, "/options")],
        ),
    ];
    let result = evaluate_request_patch_variants(
        &variants,
        10,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        None,
    );
    assert!(result.has_conflicts);
    assert!(!result.executable);
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(result.conflicts[0].lower_priority_variant_id, 80);
    assert_eq!(result.conflicts[0].lower_priority_version_id, 801);
    assert_eq!(result.conflicts[0].lower_priority_rule_ordinal, 1);
    assert_eq!(result.conflicts[0].higher_priority_variant_id, 81);
    assert_eq!(result.conflicts[0].higher_priority_version_id, 811);
    assert_eq!(result.conflicts[0].higher_priority_rule_ordinal, 1);
    assert_eq!(
        result.conflicts[0].target_relation,
        RequestPatchTargetRelation::LowerDescendantOfHigher
    );
}
