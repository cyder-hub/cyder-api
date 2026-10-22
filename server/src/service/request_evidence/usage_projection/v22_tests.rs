use super::*;
use cyder_domain::{model::BillingScene, request_evidence::v22::*, usage::v2::*};
use cyder_transform::wire_usage::*;

fn identities() -> Vec<UsageComponentIdentity> {
    vec![
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            10,
            20,
            30,
            "public",
            "native",
        )
        .unwrap(),
        UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            11,
            21,
            31,
            "tool",
            "native-tool",
        )
        .unwrap(),
    ]
}
fn wire() -> WireUsageObservation {
    wire_with_cache(40)
}
fn wire_with_cache(cache_read: i64) -> WireUsageObservation {
    let mut wire = WireUsageObservation::dispatched(WireUsageProfile::OpenAiConversation);
    wire.observe_meter(
        WireMeter::ImageInputCount,
        0,
        WireEvidenceSource::DerivedExact,
    )
    .unwrap();
    wire.observe_meter(
        WireMeter::TokenUncachedInput,
        60,
        WireEvidenceSource::DerivedExact,
    )
    .unwrap();
    wire.observe_meter(
        WireMeter::TokenCacheRead,
        cache_read,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    wire.observe_meter(
        WireMeter::TokenOutput,
        50,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    wire.observe_detail(
        WireDetail::ReasoningOutputTokens,
        5,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    wire
}
fn n(v: Option<NonnegativeV22>) -> Option<i64> {
    v.map(|n| n.get())
}
fn tool(ids: &[UsageComponentIdentity]) -> UsageComponentObservation {
    let mut tool =
        UsageComponentObservation::new(ids[1].clone(), UsageProducerProfileV2::HostedImageTool)
            .unwrap();
    tool.observe_quantity(
        IMAGE_OUTPUT_FINAL,
        2,
        UsageQuantitySource::ProviderReported,
        UsageAccountingRole::Chargeable,
        UsageObservationSemantics::TerminalAbsolute,
    )
    .unwrap();
    tool.observe_execution();
    tool.observe_quantity(
        UsageQuantityKey {
            modality: UsageModality::Image,
            ..TOKEN_OUTPUT_STANDARD
        },
        300,
        UsageQuantitySource::ProviderReported,
        UsageAccountingRole::Chargeable,
        UsageObservationSemantics::TerminalAbsolute,
    )
    .unwrap();
    for (ns, id) in [("a", "bc"), ("ab", "c")] {
        tool.observe_image_result(
            ImageResultIdentity::new(ns, id).unwrap(),
            ImageResultClass::Final,
            ImageResultSource::ProviderResponse,
            None,
            true,
            false,
        )
        .unwrap();
    }
    tool
}

#[test]
fn configured_but_unexecuted_tool_does_not_create_billing_or_partial_usage() {
    let normalized = project_request_usage_v22(
        Some(&wire()),
        WireFinality::Final,
        &identities(),
        vec![],
        true,
        true,
    )
    .unwrap();
    assert!(normalized.tool().is_none());
    assert_eq!(n(normalized.summary().known_input_tokens), Some(100));
    assert_eq!(
        n(normalized.summary().known_cache_read_input_tokens),
        Some(40)
    );
    assert_eq!(n(normalized.summary().known_output_tokens), Some(50));
    assert_eq!(n(normalized.summary().known_token_lower_bound), Some(150));
    assert_eq!(n(normalized.summary().primary_output_tokens), Some(50));
    assert!(
        normalized
            .primary()
            .usage()
            .iter()
            .filter(|q| q.purpose == UsagePurpose::Standard)
            .all(|q| q.modality == UsageModality::All)
    );
    assert_eq!(
        normalized.summary().usage_status,
        Some(UsageStatusV22::FinalComplete)
    );
}

#[test]
fn actual_hosted_tool_keeps_full_image_identities_and_one_token_contribution() {
    let ids = identities();
    let normalized = project_request_usage_v22(
        Some(&wire()),
        WireFinality::Final,
        &ids,
        vec![tool(&ids)],
        true,
        true,
    )
    .unwrap();
    assert_eq!(n(normalized.summary().known_output_tokens), Some(350));
    assert_eq!(n(normalized.summary().primary_output_tokens), Some(50));
    assert_eq!(n(normalized.summary().known_output_images), Some(2));
    assert_eq!(n(normalized.summary().known_token_lower_bound), Some(450));
    let tool = normalized.tool().unwrap();
    assert_eq!(
        tool.images()
            .iter()
            .map(|i| i.result_id.as_str())
            .collect::<Vec<_>>(),
        vec!["1:abc", "2:abc"]
    );
    assert!(tool.images().iter().all(|i| i.downstream_materialized));
}

#[test]
fn reported_image_quantity_does_not_fabricate_per_result_evidence() {
    let mut ids = identities();
    ids.truncate(1);
    let mut wire = WireUsageObservation::dispatched(WireUsageProfile::OpenrouterChatConversation);
    wire.observe_meter(
        WireMeter::ImageOutputCount,
        2,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    let normalized =
        project_request_usage_v22(Some(&wire), WireFinality::Final, &ids, vec![], true, true)
            .unwrap();
    assert_eq!(n(normalized.summary().known_output_images), Some(2));
    assert!(normalized.primary().images().is_empty());
    assert_eq!(normalized.summary().primary_output_tokens, None);
}

#[test]
fn wire_conflict_and_nonfinal_observations_keep_actual_unknown_reasons() {
    let mut wire = wire();
    wire.degrade(
        WireField::Meter(WireMeter::TokenOutput),
        WireIssueReason::SnapshotRegression,
    )
    .unwrap();
    let normalized = project_request_usage_v22(
        Some(&wire),
        WireFinality::NonFinal,
        &identities(),
        vec![],
        false,
        false,
    )
    .unwrap();
    assert_eq!(
        normalized.summary().usage_status,
        Some(UsageStatusV22::NonFinal)
    );
    assert_eq!(normalized.summary().primary_output_tokens, None);
    let output = normalized
        .primary()
        .usage()
        .iter()
        .find(|q| q.direction == UsageDirection::Output && q.purpose == UsagePurpose::Standard)
        .unwrap();
    assert_eq!(
        output.unknown_reason,
        Some(UsageUnknownReason::SnapshotRegression)
    );
    assert_eq!(output.issues[0].code, PricingIssueCodeV22::UsageConflict);
    assert_eq!(n(normalized.summary().known_input_tokens), Some(100));
}

#[test]
fn native_duplicates_and_dispatch_identity_mismatch_are_rejected() {
    let ids = identities();
    assert!(
        project_request_usage_v22(
            Some(&wire()),
            WireFinality::Final,
            &ids,
            vec![tool(&ids), tool(&ids)],
            true,
            true
        )
        .is_err()
    );
    let mut wrong = ids.clone();
    wrong[1].model_version_id += 1;
    assert!(
        project_request_usage_v22(
            Some(&wire()),
            WireFinality::Final,
            &ids,
            vec![tool(&wrong)],
            true,
            true
        )
        .is_err()
    );
}

#[test]
fn failed_downstream_formation_does_not_claim_materialized_images() {
    let ids = identities();
    let normalized = project_request_usage_v22(
        Some(&wire()),
        WireFinality::Final,
        &ids,
        vec![tool(&ids)],
        false,
        false,
    )
    .unwrap();
    assert!(
        normalized
            .tool()
            .unwrap()
            .images()
            .iter()
            .all(|i| !i.downstream_materialized)
    );
    assert_eq!(
        n(normalized.summary().primary_output_tokens),
        Some(50),
        "valid final usage does not depend on downstream success"
    );
}

#[test]
fn known_zero_cache_is_retained_even_when_an_unrelated_detail_is_missing() {
    let mut wire = wire_with_cache(0);
    wire.degrade(
        WireField::Detail(WireDetail::ReasoningOutputTokens),
        WireIssueReason::ExpectedFieldMissing,
    )
    .unwrap();
    let normalized = project_request_usage_v22(
        Some(&wire),
        WireFinality::Final,
        &identities(),
        vec![],
        true,
        true,
    )
    .unwrap();
    assert_eq!(
        normalized.summary().usage_status,
        Some(UsageStatusV22::FinalPartial)
    );
    assert_eq!(
        n(normalized.summary().known_cache_read_input_tokens),
        Some(0)
    );
    assert_eq!(n(normalized.summary().known_input_tokens), Some(60));
    assert_eq!(n(normalized.summary().primary_output_tokens), Some(50));
}

#[test]
fn decoded_zero_without_tool_invocation_is_absent_but_an_invoked_empty_tool_is_retained() {
    use cyder_transform::responses_image_tool::ResponsesImageToolReducer;
    let ids = identities();
    for (output, expected) in [
        (serde_json::json!([]), false),
        (
            serde_json::json!([{"type":"image_generation_call","id":"call-empty","status":"failed"}]),
            true,
        ),
    ] {
        let mut reducer = ResponsesImageToolReducer::default();
        reducer
            .observe_non_stream_response(&serde_json::json!({"status":"completed","output":output}))
            .unwrap();
        let native = reducer.usage_observation(ids[1].clone(), None).unwrap();
        let normalized = project_request_usage_v22(
            Some(&wire()),
            WireFinality::Final,
            &ids,
            vec![native],
            true,
            true,
        )
        .unwrap();
        assert_eq!(normalized.tool().is_some(), expected);
        if expected {
            assert_eq!(
                normalized.summary().usage_status,
                Some(UsageStatusV22::FinalPartial)
            );
        }
    }
}

#[test]
fn native_final_usage_survives_failure_after_a_complete_upstream_observation() {
    use cyder_transform::images::{NativeImagesResponse, observe_native_images_usage};
    let id = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::ImageGeneration,
        10,
        20,
        30,
        "image",
        "image",
    )
    .unwrap();
    let response = NativeImagesResponse::parse(
        br#"{"created":1,"data":[{"b64_json":"AA=="}],"usage":{"output_tokens":123}}"#,
    )
    .unwrap();
    let native = observe_native_images_usage(
        id.clone(),
        UsageProducerProfileV2::OpenAiImages,
        &response,
        None,
    )
    .unwrap();
    let normalized =
        project_request_usage_v22(None, WireFinality::Final, &[id], vec![native], false, false)
            .unwrap();
    assert_eq!(n(normalized.summary().primary_output_tokens), Some(123));
    assert_eq!(
        normalized.summary().usage_status,
        Some(UsageStatusV22::FinalComplete)
    );
    assert!(!normalized.primary().images()[0].downstream_materialized);
}
