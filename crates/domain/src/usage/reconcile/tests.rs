use super::*;
use crate::model::BillingScene;
use crate::request_evidence::facts::{
    EvidenceError, MAX_IMAGE_RESULT_ID_BYTES, Nonnegative, PricingIssueCode, UsageStatus,
};
use crate::usage::observation::UsageProducerProfile;
use crate::usage::reconcile::image_result_id;

fn component(id: u16, role: UsageComponentRole) -> UsageComponentObservation {
    let scene = if role == UsageComponentRole::Primary {
        BillingScene::ImageGeneration
    } else {
        BillingScene::HostedImageTool
    };
    let identity = UsageComponentIdentity::new(
        id,
        role,
        scene,
        10,
        20 + id as i64,
        30 + id as i64,
        "public",
        "native",
    )
    .unwrap();
    let profile = if role == UsageComponentRole::Primary {
        UsageProducerProfile::OpenAiImages
    } else {
        UsageProducerProfile::HostedImageTool
    };
    let mut c = UsageComponentObservation::new(identity, profile).unwrap();
    known(
        &mut c,
        IMAGE_OUTPUT_FINAL,
        0,
        UsageAccountingRole::Chargeable,
    );
    c
}
fn known(
    c: &mut UsageComponentObservation,
    k: UsageQuantityKey,
    n: u64,
    role: UsageAccountingRole,
) {
    c.observe_quantity(
        k,
        n,
        UsageQuantitySource::ProviderReported,
        role,
        UsageObservationSemantics::TerminalAbsolute,
    )
    .unwrap();
}
fn input(modality: UsageModality, cache: UsageCache) -> UsageQuantityKey {
    UsageQuantityKey {
        modality,
        cache,
        ..TOKEN_INPUT_STANDARD
    }
}
fn output(modality: UsageModality) -> UsageQuantityKey {
    UsageQuantityKey {
        modality,
        ..TOKEN_OUTPUT_STANDARD
    }
}
fn provider(k: UsageQuantityKey) -> UsageQuantityKey {
    UsageQuantityKey {
        purpose: UsagePurpose::ProviderTotal,
        ..k
    }
}
// Inspect one real owner: no request-wide quantity aggregate is persisted.
struct ReconciledOwner {
    body: OwnerBillingUsage,
    summary: ReconciledUsageSummary,
}
fn normalize(
    cs: Vec<UsageComponentObservation>,
    finality: UsageFactFinality,
) -> Result<ReconciledOwner, EvidenceError> {
    assert_eq!(cs.len(), 1);
    let fact = request(cs, finality);
    let (body, status) = normalize_owner_observation(&fact.components()[0], &fact)?;
    let summary = summarize_billing_usage(body.usage(), status)?;
    Ok(ReconciledOwner { body, summary })
}
fn request(cs: Vec<UsageComponentObservation>, finality: UsageFactFinality) -> RequestUsageFact {
    let mut request = RequestUsageObservation::default();
    for c in cs {
        request.add_component(c).unwrap();
    }
    request.freeze(finality).unwrap()
}
fn number(n: Option<Nonnegative>) -> Option<i64> {
    n.map(|n| n.get())
}

#[test]
fn disclosed_input_total_wins_over_cache_partitions_without_double_counting() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Aggregate),
        100,
        UsageAccountingRole::Chargeable,
    );
    for (cache, n) in [
        (UsageCache::Uncached, 60),
        (UsageCache::Read, 30),
        (UsageCache::Write, 10),
    ] {
        known(
            &mut c,
            input(UsageModality::All, cache),
            n,
            UsageAccountingRole::Chargeable,
        );
    }
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_input_tokens), Some(100));
    assert_eq!(number(n.summary.known_cache_read_input_tokens), Some(30));
    assert_eq!(number(n.summary.known_token_lower_bound), Some(100));
    assert_eq!(
        n.body.usage.len(),
        5,
        "all source quantities remain in detail"
    );
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalComplete));
}

#[test]
fn missing_cache_partition_keeps_disclosed_total_but_does_not_invent_cache_zero() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Aggregate),
        100,
        UsageAccountingRole::Chargeable,
    );
    c.mark_unknown(
        input(UsageModality::All, UsageCache::Read),
        UsageAccountingRole::Chargeable,
        UsageUnknownReason::NotObserved,
    )
    .unwrap();
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_input_tokens), Some(100));
    assert_eq!(n.summary.known_cache_read_input_tokens, None);
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
    assert!(
        n.body
            .usage
            .iter()
            .any(|q| q.unknown_reason == Some(UsageUnknownReason::NotObserved))
    );
}

#[test]
fn partial_known_input_does_not_produce_a_false_cache_ratio() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Read),
        30,
        UsageAccountingRole::Chargeable,
    );
    c.mark_unknown(
        input(UsageModality::All, UsageCache::Uncached),
        UsageAccountingRole::Chargeable,
        UsageUnknownReason::NotObserved,
    )
    .unwrap();
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_input_tokens), Some(30));
    assert_eq!(n.summary.known_cache_read_input_tokens, None);
}

#[test]
fn cache_conflict_is_local_and_does_not_hide_valid_primary_output() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Aggregate),
        10,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Read),
        11,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        output(UsageModality::All),
        7,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_input_tokens), Some(10));
    assert_eq!(n.summary.known_cache_read_input_tokens, None);
    assert_eq!(number(n.summary.primary_output_tokens), Some(7));
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
}

#[test]
fn multimodal_provider_total_and_reasoning_detail_are_never_added_twice() {
    let mut c = component(1, UsageComponentRole::Primary);
    let all = output(UsageModality::All);
    known(
        &mut c,
        provider(all),
        50,
        UsageAccountingRole::ReconciliationTotal,
    );
    known(
        &mut c,
        output(UsageModality::Text),
        20,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        output(UsageModality::Image),
        30,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        UsageQuantityKey {
            purpose: UsagePurpose::Reasoning,
            ..output(UsageModality::Text)
        },
        5,
        UsageAccountingRole::Detail,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_tokens), Some(50));
    assert_eq!(number(n.summary.known_token_lower_bound), Some(50));
    assert_eq!(number(n.summary.primary_output_tokens), Some(50));
    assert_eq!(
        n.body
            .usage
            .iter()
            .find(|q| q.purpose == UsagePurpose::ProviderTotal)
            .unwrap()
            .accounting_role,
        None
    );
}

#[test]
fn provider_total_remains_visible_with_missing_modal_partition() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        provider(output(UsageModality::All)),
        50,
        UsageAccountingRole::ReconciliationTotal,
    );
    known(
        &mut c,
        output(UsageModality::Text),
        20,
        UsageAccountingRole::Chargeable,
    );
    c.mark_unknown(
        output(UsageModality::Image),
        UsageAccountingRole::Chargeable,
        UsageUnknownReason::NotObserved,
    )
    .unwrap();
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_tokens), Some(50));
    assert_eq!(
        number(n.summary.known_token_lower_bound),
        Some(20),
        "only independent Token evidence contributes to the lower bound"
    );
    assert_eq!(
        number(n.summary.primary_output_tokens),
        Some(50),
        "a trusted final total determines output even when a split is absent"
    );
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
}

#[test]
fn conflicting_modal_partition_does_not_become_a_trusted_final_output() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        provider(output(UsageModality::All)),
        50,
        UsageAccountingRole::ReconciliationTotal,
    );
    known(
        &mut c,
        output(UsageModality::Text),
        20,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        output(UsageModality::Image),
        31,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_tokens), Some(50));
    assert_eq!(n.summary.primary_output_tokens, None);
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
    assert!(
        n.body
            .usage
            .iter()
            .filter(|q| q.measure == UsageMeasure::Token)
            .all(|q| q
                .issues
                .iter()
                .any(|i| i.code == PricingIssueCode::UsageConflict))
    );
}

#[test]
fn total_plus_detail_does_not_need_a_complete_detail_partition() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        output(UsageModality::All),
        40,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        output(UsageModality::Image),
        30,
        UsageAccountingRole::Detail,
    );
    known(
        &mut c,
        UsageQuantityKey {
            purpose: UsagePurpose::Reasoning,
            ..output(UsageModality::Text)
        },
        5,
        UsageAccountingRole::Detail,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_tokens), Some(40));
    assert_eq!(number(n.summary.known_token_lower_bound), Some(40));
    assert_eq!(number(n.summary.primary_output_tokens), Some(40));
}

#[test]
fn image_count_and_image_tokens_have_separate_units() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        IMAGE_OUTPUT_FINAL,
        2,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        output(UsageModality::Image),
        400,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_images), Some(2));
    assert_eq!(number(n.summary.known_output_tokens), Some(400));
    assert_eq!(number(n.summary.known_token_lower_bound), Some(400));
    assert_eq!(number(n.summary.primary_output_tokens), Some(400));
    assert!(
        n.body.images.is_empty(),
        "a count does not create image identities"
    );
}

#[test]
fn zero_missing_not_applicable_and_nonfinal_are_distinct() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        output(UsageModality::All),
        0,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c.clone()], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.primary_output_tokens), Some(0));
    let n = normalize(vec![c], UsageFactFinality::NonFinal).unwrap();
    assert_eq!(number(n.summary.known_output_tokens), Some(0));
    assert_eq!(n.summary.primary_output_tokens, None);
    assert_eq!(n.summary.usage_status, Some(UsageStatus::NonFinal));
    assert_eq!(
        super::super::owners::normalize_request_usage(&RequestUsageFact::not_applicable()).unwrap(),
        super::super::owners::NormalizedRequestUsage::default()
    );
}

#[test]
fn known_lower_bound_never_substitutes_for_missing_final_primary_output() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        output(UsageModality::Text),
        5,
        UsageAccountingRole::Chargeable,
    );
    c.mark_unknown(
        output(UsageModality::Image),
        UsageAccountingRole::Chargeable,
        UsageUnknownReason::NotObserved,
    )
    .unwrap();
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_token_lower_bound), Some(5));
    assert_eq!(number(n.summary.known_output_tokens), Some(5));
    assert_eq!(n.summary.primary_output_tokens, None);
}

#[test]
fn hosted_tool_contributes_once_without_increasing_primary_output() {
    use super::super::owners::{OwnerQuantity, normalize_request_usage};
    let mut primary = component(1, UsageComponentRole::Primary);
    let mut tool = component(2, UsageComponentRole::HostedImageTool);
    known(
        &mut primary,
        output(UsageModality::Text),
        5,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut tool,
        output(UsageModality::Image),
        11,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut tool,
        IMAGE_OUTPUT_FINAL,
        2,
        UsageAccountingRole::Chargeable,
    );
    let n =
        normalize_request_usage(&request(vec![primary, tool], UsageFactFinality::Final)).unwrap();
    let p = n.primary().unwrap().summary();
    let t = n.tools()[0].summary();
    assert_eq!(p.known(OwnerQuantity::Output), Some(5));
    assert_eq!(t.known(OwnerQuantity::Output), Some(11));
    assert_eq!(t.known(OwnerQuantity::OutputImages), Some(2));
    assert_eq!(
        p.known(OwnerQuantity::LowerBound).unwrap() + t.known(OwnerQuantity::LowerBound).unwrap(),
        16
    );
    assert_eq!(n.tools().len(), 1);
}

#[test]
fn actual_hosted_tools_keep_distinct_identities_and_quantities() {
    use super::super::owners::{OwnerQuantity, normalize_request_usage};
    let primary = component(1, UsageComponentRole::Primary);
    let mut a = component(2, UsageComponentRole::HostedImageTool);
    let mut b = component(3, UsageComponentRole::HostedImageTool);
    known(
        &mut a,
        output(UsageModality::Image),
        7,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut b,
        output(UsageModality::Image),
        11,
        UsageAccountingRole::Chargeable,
    );
    let n =
        normalize_request_usage(&request(vec![primary, a, b], UsageFactFinality::Final)).unwrap();
    assert_eq!(n.tools().len(), 2);
    assert_eq!(n.tools()[0].identity().component_id, 2);
    assert_eq!(n.tools()[1].identity().component_id, 3);
    assert_eq!(n.tools()[0].summary().known(OwnerQuantity::Output), Some(7));
    assert_eq!(
        n.tools()[1].summary().known(OwnerQuantity::Output),
        Some(11)
    );
}

#[test]
fn owner_summaries_keep_exact_large_integers_without_a_request_i64_sum() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        output(UsageModality::All),
        9_007_199_254_740_993,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(
        number(n.summary.known_output_tokens),
        Some(9_007_199_254_740_993)
    );
    let mut primary = component(1, UsageComponentRole::Primary);
    let mut tool = component(2, UsageComponentRole::HostedImageTool);
    known(
        &mut primary,
        output(UsageModality::All),
        i64::MAX as u64,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut tool,
        output(UsageModality::All),
        1,
        UsageAccountingRole::Chargeable,
    );
    let n = super::super::owners::normalize_request_usage(&request(
        vec![primary, tool],
        UsageFactFinality::Final,
    ))
    .unwrap();
    assert_eq!(
        n.primary()
            .unwrap()
            .summary()
            .known(super::super::owners::OwnerQuantity::Output),
        Some(i64::MAX as u64)
    );
    assert_eq!(
        n.tools()[0]
            .summary()
            .known(super::super::owners::OwnerQuantity::Output),
        Some(1)
    );
}

fn add_image(
    c: &mut UsageComponentObservation,
    ns: &str,
    id: &str,
    class: ImageResultClass,
    spec: Option<ImageSpec>,
    materialized: bool,
) {
    c.observe_image_result(
        ImageResultIdentity::new(ns, id).unwrap(),
        class,
        ImageResultSource::ProviderResponse,
        spec,
        true,
        materialized,
    )
    .unwrap();
}

#[test]
fn complete_image_identity_prevents_namespace_and_concatenation_collisions() {
    let mut c = component(1, UsageComponentRole::Primary);
    for (ns, id) in [("a", "bc"), ("ab", "c"), ("other", "bc"), ("图", "像")] {
        add_image(&mut c, ns, id, ImageResultClass::Final, None, false);
    }
    known(
        &mut c,
        IMAGE_OUTPUT_FINAL,
        4,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    let ids = n
        .body
        .images
        .iter()
        .map(|i| i.result_id.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 4);
    assert!(ids.contains("1:abc") && ids.contains("2:abc") && ids.contains("3:图像"));
    assert_eq!(
        image_result_id(&ImageResultIdentity::new("a".repeat(128), "b".repeat(128)).unwrap()).len(),
        MAX_IMAGE_RESULT_ID_BYTES
    );
}

#[test]
fn image_specs_and_materialization_stay_attached_to_actual_identity() {
    let mut c = component(1, UsageComponentRole::Primary);
    let dimensions = |width, height, source| ImageSpec {
        width: Some(ImageSpecValue {
            value: width,
            source,
        }),
        height: Some(ImageSpecValue {
            value: height,
            source,
        }),
        ..Default::default()
    };
    add_image(
        &mut c,
        "ns",
        "second",
        ImageResultClass::Final,
        Some(dimensions(200, 100, ImageSpecSource::DecodedHeader)),
        false,
    );
    add_image(
        &mut c,
        "ns",
        "first",
        ImageResultClass::Final,
        Some(dimensions(10, 20, ImageSpecSource::RequestDeclared)),
        true,
    );
    known(
        &mut c,
        IMAGE_OUTPUT_FINAL,
        2,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    let first = n
        .body
        .images
        .iter()
        .find(|i| i.result_id == "2:nsfirst")
        .unwrap();
    assert!(first.downstream_materialized);
    assert_eq!(
        first
            .spec
            .as_ref()
            .unwrap()
            .dimensions
            .as_ref()
            .unwrap()
            .source,
        ImageSpecSource::RequestDeclared
    );
    let second = n
        .body
        .images
        .iter()
        .find(|i| i.result_id == "2:nssecond")
        .unwrap();
    assert!(!second.downstream_materialized);
    assert_eq!(
        second
            .spec
            .as_ref()
            .unwrap()
            .dimensions
            .as_ref()
            .unwrap()
            .width,
        200
    );
}

#[test]
fn mixed_source_dimensions_are_not_invented_as_a_same_source_pair() {
    let mut c = component(1, UsageComponentRole::Primary);
    let s = ImageSpec {
        width: Some(ImageSpecValue {
            value: 200,
            source: ImageSpecSource::ProviderReported,
        }),
        height: Some(ImageSpecValue {
            value: 100,
            source: ImageSpecSource::RequestDeclared,
        }),
        ..Default::default()
    };
    add_image(&mut c, "ns", "a", ImageResultClass::Final, Some(s), false);
    known(
        &mut c,
        IMAGE_OUTPUT_FINAL,
        1,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(n.body.images[0].spec, None);
    assert_eq!(
        n.body.images[0].issues[0].code,
        PricingIssueCode::UsageConflict
    );
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
}

#[test]
fn quantity_result_mismatch_keeps_both_facts_and_excludes_preview_and_thought() {
    let mut c = component(1, UsageComponentRole::Primary);
    add_image(&mut c, "ns", "final", ImageResultClass::Final, None, true);
    add_image(
        &mut c,
        "ns",
        "preview",
        ImageResultClass::Preview,
        None,
        false,
    );
    add_image(
        &mut c,
        "ns",
        "thought",
        ImageResultClass::Thought,
        None,
        false,
    );
    known(
        &mut c,
        IMAGE_OUTPUT_FINAL,
        2,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_images), Some(2));
    assert_eq!(n.body.images.len(), 3);
    assert_eq!(
        n.body
            .usage
            .iter()
            .find(|q| q.measure == UsageMeasure::Image)
            .unwrap()
            .issues[0]
            .code,
        PricingIssueCode::ImageQuantityConflict
    );
    assert_eq!(n.summary.primary_output_tokens, None);
    assert_eq!(number(n.summary.known_token_lower_bound), Some(0));
}

#[test]
fn independent_reference_and_mask_images_are_both_counted() {
    let mut c = component(1, UsageComponentRole::Primary);
    for (purpose, n) in [
        (UsagePurpose::ReferenceImage, 2),
        (UsagePurpose::MaskImage, 1),
    ] {
        known(
            &mut c,
            UsageQuantityKey {
                measure: UsageMeasure::Image,
                direction: UsageDirection::Input,
                modality: UsageModality::Image,
                cache: UsageCache::NotApplicable,
                purpose,
                scope: UsageObservationScope::Component,
            },
            n,
            UsageAccountingRole::Chargeable,
        );
    }
    assert_eq!(
        number(
            normalize(vec![c], UsageFactFinality::Final)
                .unwrap()
                .summary
                .known_input_images
        ),
        Some(3)
    );
}

#[test]
fn scope_collisions_cannot_be_flattened_into_duplicate_dimensions() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        TOKEN_INPUT_STANDARD,
        3,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        UsageQuantityKey {
            scope: UsageObservationScope::Invocation,
            ..TOKEN_INPUT_STANDARD
        },
        3,
        UsageAccountingRole::Chargeable,
    );
    assert!(normalize(vec![c], UsageFactFinality::Final).is_err());
}

#[test]
fn incomplete_cache_partition_still_cannot_exceed_the_disclosed_total() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Aggregate),
        10,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Uncached),
        8,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Read),
        8,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_input_tokens), Some(10));
    assert_eq!(n.summary.known_cache_read_input_tokens, None);
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
}

#[test]
fn disjoint_details_cannot_together_exceed_the_parent_output() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        output(UsageModality::All),
        40,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        output(UsageModality::Text),
        30,
        UsageAccountingRole::Detail,
    );
    known(
        &mut c,
        output(UsageModality::Image),
        30,
        UsageAccountingRole::Detail,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(number(n.summary.known_output_tokens), Some(40));
    assert_eq!(n.summary.primary_output_tokens, None);
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
}

#[test]
fn crossing_aggregates_remain_partial_without_summing_overlapping_tokens() {
    let mut c = component(1, UsageComponentRole::Primary);
    known(
        &mut c,
        input(UsageModality::All, UsageCache::Uncached),
        30,
        UsageAccountingRole::Chargeable,
    );
    known(
        &mut c,
        input(UsageModality::Text, UsageCache::Aggregate),
        25,
        UsageAccountingRole::Chargeable,
    );
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert!(number(n.summary.known_input_tokens).unwrap() <= 30);
    assert!(number(n.summary.known_token_lower_bound).unwrap() <= 30);
    assert_eq!(n.summary.usage_status, Some(UsageStatus::FinalPartial));
}

#[test]
fn terminal_request_without_any_terminal_usage_observation_stays_nonfinal() {
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        10,
        20,
        30,
        "public",
        "native",
    )
    .unwrap();
    let mut c =
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversation).unwrap();
    c.observe_quantity(
        TOKEN_OUTPUT_STANDARD,
        5,
        UsageQuantitySource::ProviderReported,
        UsageAccountingRole::Chargeable,
        UsageObservationSemantics::Absolute,
    )
    .unwrap();
    let n = normalize(vec![c], UsageFactFinality::Final).unwrap();
    assert_eq!(n.summary.usage_status, Some(UsageStatus::NonFinal));
    assert_eq!(number(n.summary.known_token_lower_bound), Some(5));
    assert_eq!(number(n.summary.known_output_tokens), Some(5));
    assert_eq!(n.summary.primary_output_tokens, None);
}

#[test]
fn normalized_owner_budget_counts_spare_slots_and_owned_identity_buffers() {
    use super::super::owners::{NormalizedOwnerUsage, normalize_request_usage};
    let fact = request(
        vec![
            component(1, UsageComponentRole::Primary),
            component(2, UsageComponentRole::HostedImageTool),
        ],
        UsageFactFinality::Final,
    );
    let mut normalized = normalize_request_usage(&fact).unwrap();
    let before = normalized.owned_size_bytes().unwrap();
    normalized.tools.reserve(4096);
    assert!(
        normalized.owned_size_bytes().unwrap()
            >= before + 1024 * std::mem::size_of::<NormalizedOwnerUsage>()
    );
    let before = normalized.owned_size_bytes().unwrap();
    normalized
        .primary
        .as_mut()
        .unwrap()
        .body
        .usage
        .reserve(4096);
    assert!(
        normalized.owned_size_bytes().unwrap()
            >= before + 1024 * std::mem::size_of::<BillingUsage>()
    );
    let before = normalized.owned_size_bytes().unwrap();
    let name = String::with_capacity(4096) + "name";
    normalized.tools[0].identity.public_name = UsageText::new(name, MAX_USAGE_NAME_BYTES).unwrap();
    assert!(normalized.owned_size_bytes().unwrap() >= before + 4000);
}
