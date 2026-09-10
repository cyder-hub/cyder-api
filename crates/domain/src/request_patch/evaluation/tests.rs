use super::*;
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
        source_id: 10,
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

    let result = evaluate_request_patch_variants(&variants, 10, Some(20), Some("fast"));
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), Some("fast"));
    assert!(!result.executable);
    assert!(!result.exposed_in_models);
    assert!(result.layers.iter().any(|layer| {
        layer.origin == RequestPatchVariantOrigin::SourceSuffix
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), None);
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), Some("fast"));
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), None);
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), Some("tools"));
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
        Some(20),
        Some("fast"),
    );
    assert!(inherited.executable);
    assert_eq!(inherited.effective_rules[0].source_version_id, 401);
    assert!(inherited.exposed_in_models == false);

    let no_source = evaluate_request_patch_variants(&[model], 10, Some(20), Some("fast"));
    assert!(!no_source.executable);
    assert_eq!(
        no_source.failure_reason.as_deref(),
        Some("enabled Model suffix Variant has no Rules and no enabled Source suffix Rules")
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), Some("fast"));
    assert!(!result.executable);
    assert_eq!(
        result.failure_reason.as_deref(),
        Some("enabled Source suffix Variant has no Rules")
    );
    let source_suffix = result
        .layers
        .iter()
        .find(|layer| layer.origin == RequestPatchVariantOrigin::SourceSuffix)
        .expect("configured Source suffix layer should exist");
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), Some("fast"));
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
    let suffix = evaluate_request_patch_variants(&variants, 10, Some(20), Some("disabled"));
    assert!(!suffix.executable);
    assert!(!suffix.exposed_in_models);
    assert!(suffix.failure_reason.is_some());

    let base = evaluate_request_patch_variants(&[], 10, Some(20), None);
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
    let result = evaluate_request_patch_variants(&variants, 10, Some(20), None);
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
