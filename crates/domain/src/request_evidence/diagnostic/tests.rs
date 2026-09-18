use super::*;
use crate::{
    canonical::CanonicalJsonCodec,
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
    },
    enums::{DownstreamProtocol, ExecutionStage, RequestPatchOperation, RequestPatchPlacement},
    request_evidence::{ChannelApiSelectionReason, RequestRecordId, TransformSegmentV3},
    request_patch::RequestPatchApplicability,
    usage::{UsageField, UsageFieldSet, UsageIssueReason},
};

const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";

fn request_id() -> RequestRecordId {
    RequestRecordId::parse(REQUEST_ID).unwrap()
}
fn collector() -> DiagnosticCollectorV5 {
    DiagnosticCollectorV5::new(request_id())
}
fn selected() -> ChannelApiSelectedDetailV3 {
    let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        },
        request_contract: ApiRequestContractId::Responses,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    let snapshot = crate::request_evidence::SelectedChannelApiSnapshot::current_for_test(
        identity,
        DownstreamProtocol::Openai,
        None,
        None,
    )
    .unwrap();
    ChannelApiSelectedDetailV3::capture(&snapshot, DownstreamProtocol::Openai).unwrap()
}
fn applied(index: usize) -> PatchRuleAppliedDetailV2 {
    PatchRuleAppliedDetailV2 {
        variant_id: 10,
        version_id: 100,
        rule_ordinal: index as u16 + 1,
        origin: PatchVariantOriginV2::ProviderBase,
        placement: RequestPatchPlacement::Body,
        target: DiagnosticTextV1::new(&format!("field.{index}")),
        action: RequestPatchOperation::Set,
        application_order: index as u32 + 1,
    }
}
fn patch_evaluated() -> PatchEvaluatedDetailV2 {
    PatchEvaluatedDetailV2 {
        provider_id: 1,
        request_contract: ApiRequestContractId::Responses,
        applicability: RequestPatchApplicability::Applicable,
        model_id: Some(2),
        suffix: None,
        executable: true,
        relevant_layer_count: 2,
        applied_count: 0,
        overridden_count: 0,
        conflict_count: 0,
        failure: None,
    }
}
fn event(sequence: usize, detail: DiagnosticDetailV5) -> DiagnosticEventV5 {
    super::event::DiagnosticEventV5::try_new(
        request_id(),
        sequence,
        ExecutionStage::Capability,
        2,
        detail,
    )
    .unwrap()
}
fn timeline(
    events: Vec<DiagnosticEventV5>,
) -> Result<DiagnosticTimelineV3, DiagnosticTimelineError> {
    DiagnosticTimelineV3::from_final_events(request_id(), events)
}
fn decode_value(
    value: &serde_json::Value,
) -> Result<DiagnosticTimelineV3, DiagnosticTimelineError> {
    let bytes = CanonicalJsonCodec::try_new(MAX_DIAGNOSTIC_PAYLOAD_BYTES, 32)
        .unwrap()
        .encode(value)
        .unwrap();
    DiagnosticTimelineV3::decode(3, std::str::from_utf8(bytes.as_slice()).unwrap())
}

#[test]
fn channel_timeline_has_independent_canonical_golden_and_domain_separated_digest() {
    let mut collector = collector();
    collector
        .try_record(
            ExecutionStage::Capability,
            2,
            DiagnosticDetailV5::ChannelApiSelected(selected()),
        )
        .unwrap();
    let timeline = timeline(collector.into_events()).unwrap();
    let golden = include_str!("fixtures/channel_timeline_v3.json").trim_end();
    assert_eq!(timeline.canonical_payload(), golden);
    assert_eq!(golden.len(), 1316);
    assert_eq!(
        timeline.digest().to_hex(),
        "7280c42f63bf7974c8dc63ad6fc97c7721f32a257ca059e7af2a419a270e1405"
    );
    assert_eq!(DiagnosticTimelineV3::decode(3, golden).unwrap(), timeline);
    for forbidden in [
        "source_id",
        "source_version_id",
        "SOURCE_BASE",
        "secret",
        "api_key",
        "base_url",
    ] {
        assert!(!golden.contains(forbidden));
    }
}

#[test]
fn channel_selection_counts_are_bounded_by_the_code_owned_api_set() {
    assert!(
        DiagnosticDetailV5::ChannelApiSelected(selected())
            .validate()
            .is_ok()
    );
    for (total, eligible, matches) in [(4, 1, 0), (3, 4, 0), (3, 1, 2), (3, 0, 0), (u32::MAX, 1, 0)]
    {
        let mut detail = selected();
        detail.total_count = total;
        detail.eligible_count = eligible;
        detail.protocol_match_count = matches;
        assert!(
            DiagnosticDetailV5::ChannelApiSelected(detail)
                .validate()
                .is_err()
        );
    }
}

#[test]
fn channel_reason_cannot_claim_a_protocol_match_or_unique_api_that_does_not_exist() {
    let mut detail = selected();
    detail.reason = ChannelApiSelectionReason::ProtocolMatch;
    detail.protocol_match_count = 1;
    assert!(
        DiagnosticDetailV5::ChannelApiSelected(detail.clone())
            .validate()
            .is_err()
    );
    detail.downstream_protocol = DownstreamProtocol::Responses;
    let snapshot = crate::request_evidence::SelectedChannelApiSnapshot::current_for_test(
        detail.identity,
        detail.downstream_protocol,
        None,
        None,
    )
    .unwrap();
    detail.generation_selection = snapshot.generation_selection().cloned();
    assert!(
        DiagnosticDetailV5::ChannelApiSelected(detail.clone())
            .validate()
            .is_ok()
    );
    detail.protocol_match_count = 0;
    assert!(
        DiagnosticDetailV5::ChannelApiSelected(detail.clone())
            .validate()
            .is_err()
    );
    detail.reason = ChannelApiSelectionReason::OnlyLegalApi;
    detail.eligible_count = 2;
    assert!(
        DiagnosticDetailV5::ChannelApiSelected(detail)
            .validate()
            .is_err()
    );
}

#[test]
fn planning_failure_is_static_and_does_not_fabricate_a_selected_identity() {
    let mut detail = ChannelApiPlanningFailedDetailV3 {
generation_planning_failure: Some(crate::request_evidence::FrozenGenerationPlanningFailure::try_from(crate::request_evidence::FrozenGenerationPlanningFailureInput {
            policy: crate::request_evidence::FrozenGenerationApiPolicy::capture(1, 11, ChannelType::Openai, crate::channel::GenerationApiPolicy::initial(ChannelType::Openai)).unwrap(),
            model_id: 2, model_version_id: 22, downstream_protocol: DownstreamProtocol::Anthropic,
            candidates: ChannelType::Openai.generation_api_priority().iter().map(|&api_id| crate::request_evidence::GenerationCandidateEvidence {
                api_id, disposition: crate::request_evidence::GenerationCandidateDisposition::Excluded { reason: crate::request_evidence::GenerationCandidateExclusion::SemanticRejected },
            }).collect(),
        }).unwrap()),
        provider_id: 1,
        channel_type: ChannelType::Openai,
        operation: crate::enums::RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Anthropic,
        failure: ChannelApiPlanningFailureV2::NoLegalApi,
        total_count: 2,
        eligible_count: 0,
        protocol_match_count: 0,
    };
    let failed = DiagnosticDetailV5::ChannelApiPlanningFailed(detail.clone());
    assert!(failed.validate().is_ok());
    let json = serde_json::to_string(&failed).unwrap();
    assert!(!json.contains("identity"));
    assert!(!json.contains("selected_api"));
    detail.eligible_count = 1;
    assert!(
        DiagnosticDetailV5::ChannelApiPlanningFailed(detail.clone())
            .validate()
            .is_err()
    );
    detail.failure = ChannelApiPlanningFailureV2::AmbiguousApi;
    assert!(
        DiagnosticDetailV5::ChannelApiPlanningFailed(detail.clone())
            .validate()
            .is_err()
    );
    detail.eligible_count = 2;
    detail.generation_planning_failure = None;
    assert!(
        DiagnosticDetailV5::ChannelApiPlanningFailed(detail.clone())
            .validate()
            .is_ok()
    );
    detail.provider_id = 0;
    assert!(
        DiagnosticDetailV5::ChannelApiPlanningFailed(detail)
            .validate()
            .is_err()
    );
}

#[test]
fn current_decoders_reject_historical_source_fields_and_old_versions() {
    let baseline: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/channel_timeline_v3.json")).unwrap();
    for field in [
        "source_id",
        "source_version_id",
        "secret",
        "source_mode",
        "default_source_id",
    ] {
        let mut value = baseline.clone();
        value["events"][0]["detail"]["detail"][field] = serde_json::json!(3);
        assert!(decode_value(&value).is_err());
    }
    let mut value = baseline.clone();
    value["schema_version"] = serde_json::json!(1);
    assert!(decode_value(&value).is_err());
    let mut value = baseline.clone();
    value["events"][0]["event_schema_version"] = serde_json::json!(3);
    assert!(decode_value(&value).is_err());
    let mut value = baseline;
    value["events"][0]["detail"]["detail_kind"] = serde_json::json!("SOURCE_SELECTED");
    assert!(decode_value(&value).is_err());
}

#[test]
fn text_and_summary_deserialization_cannot_bypass_utf8_byte_limits_or_metadata() {
    for text in ["a".repeat(1500), "🚀".repeat(500), "界".repeat(500)] {
        let bounded = DiagnosticTextV1::new(&text);
        assert!(bounded.truncated());
        assert!(bounded.value().len() <= MAX_DIAGNOSTIC_TEXT_BYTES_V1);
        assert_eq!(
            serde_json::from_value::<DiagnosticTextV1>(serde_json::to_value(&bounded).unwrap())
                .unwrap(),
            bounded
        );
        let summary = DiagnosticSummaryV1::from_template(text);
        assert!(summary.value().len() <= MAX_DIAGNOSTIC_SUMMARY_BYTES_V1);
        assert_eq!(
            serde_json::from_value::<DiagnosticSummaryV1>(serde_json::to_value(&summary).unwrap())
                .unwrap(),
            summary
        );
    }
    for invalid in [
        serde_json::json!({"value":"a".repeat(1025),"truncated":false,"original_bytes":1025}),
        serde_json::json!({"value":"short","truncated":true,"original_bytes":2048}),
        serde_json::json!({"value":"short","truncated":false,"original_bytes":100}),
        serde_json::json!({"value":"a".repeat(1024),"truncated":true,"original_bytes":1024}),
        serde_json::json!({"value":"safe","truncated":false,"original_bytes":4,"secret":"untrusted"}),
    ] {
        assert!(serde_json::from_value::<DiagnosticTextV1>(invalid).is_err());
    }
    let invalid =
        serde_json::json!({"value":"a".repeat(513),"truncated":false,"original_bytes":513});
    assert!(serde_json::from_value::<DiagnosticSummaryV1>(invalid).is_err());
}

#[test]
fn patch_contract_applicability_and_conflicts_cannot_claim_executability() {
    for applicability in [
        RequestPatchApplicability::UnsupportedRequestContract,
        RequestPatchApplicability::DuplicateScope,
        RequestPatchApplicability::InvalidRules,
    ] {
        let mut detail = patch_evaluated();
        detail.applicability = applicability;
        assert!(
            DiagnosticDetailV5::PatchEvaluated(detail)
                .validate()
                .is_err()
        );
    }
    let mut detail = patch_evaluated();
    detail.request_contract = ApiRequestContractId::OpenaiEmbeddings;
    assert!(
        DiagnosticDetailV5::PatchEvaluated(detail)
            .validate()
            .is_err()
    );
    let mut detail = patch_evaluated();
    detail.conflict_count = 1;
    assert!(
        DiagnosticDetailV5::PatchEvaluated(detail.clone())
            .validate()
            .is_err()
    );
    detail.executable = false;
    detail.failure = Some(PatchEvaluationFailureKindV2::Conflict);
    assert!(
        DiagnosticDetailV5::PatchEvaluated(detail.clone())
            .validate()
            .is_ok()
    );
    detail.conflict_count = 0;
    assert!(
        DiagnosticDetailV5::PatchEvaluated(detail)
            .validate()
            .is_err()
    );
}

#[test]
fn disabled_layers_preserve_applicability_and_model_suffix_tombstone_state() {
    let mut detail = PatchLayerDetailV2 {
        applicability: RequestPatchApplicability::InvalidRules,
        variant_id: 10,
        version_id: 100,
        origin: PatchVariantOriginV2::ProviderBase,
        status: PatchLayerStatusV1::Dormant,
        rule_count: 1,
        enabled: false,
        tombstone: false,
    };
    assert!(
        DiagnosticDetailV5::PatchLayer(detail.clone())
            .validate()
            .is_ok()
    );
    detail.status = PatchLayerStatusV1::Effective;
    assert!(
        DiagnosticDetailV5::PatchLayer(detail.clone())
            .validate()
            .is_err()
    );
    detail.status = PatchLayerStatusV1::Masked;
    detail.tombstone = true;
    assert!(
        DiagnosticDetailV5::PatchLayer(detail.clone())
            .validate()
            .is_err()
    );
    detail.origin = PatchVariantOriginV2::ModelSuffix;
    assert!(
        DiagnosticDetailV5::PatchLayer(detail.clone())
            .validate()
            .is_ok()
    );
    detail.enabled = true;
    assert!(DiagnosticDetailV5::PatchLayer(detail).validate().is_err());
}

#[test]
fn rejected_collector_input_does_not_change_observed_events_or_omissions() {
    let mut collector = collector();
    let before = collector.clone();
    assert!(
        collector
            .try_record(
                ExecutionStage::Capability,
                -1,
                DiagnosticDetailV5::ChannelApiSelected(selected())
            )
            .is_err()
    );
    assert_eq!(collector, before);
    let mut invalid = selected();
    invalid.eligible_count = 0;
    assert!(
        collector
            .try_record(
                ExecutionStage::Capability,
                1,
                DiagnosticDetailV5::ChannelApiSelected(invalid)
            )
            .is_err()
    );
    assert_eq!(collector, before);
    collector
        .try_record(
            ExecutionStage::Capability,
            1,
            DiagnosticDetailV5::ChannelApiSelected(selected()),
        )
        .unwrap();
    let before = collector.clone();
    assert!(
        collector
            .try_record(
                ExecutionStage::Capability,
                2,
                DiagnosticDetailV5::ChannelApiSelected(selected())
            )
            .is_err()
    );
    assert_eq!(collector, before);
    assert_eq!(collector.into_events().len(), 1);
}

#[test]
fn untrusted_uuid_cannot_mutate_collection_or_enter_even_an_empty_timeline() {
    let invalid: RequestRecordId = serde_json::from_value(serde_json::json!("not-a-uuid")).unwrap();
    let mut collector = DiagnosticCollectorV5::new(invalid.clone());
    let before = collector.clone();
    assert!(
        collector
            .try_record(
                ExecutionStage::Governance,
                0,
                DiagnosticDetailV5::GovernanceAdmitted
            )
            .is_err()
    );
    assert_eq!(collector, before);
    assert!(DiagnosticTimelineV3::from_final_events(invalid, vec![]).is_err());
    assert!(timeline(vec![]).unwrap().events().is_empty());
}

#[test]
fn timeline_revalidates_singleton_and_usage_domain_budgets_without_the_collector() {
    for detail in [
        DiagnosticDetailV5::ChannelApiSelected(selected()),
        DiagnosticDetailV5::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow)),
        DiagnosticDetailV5::GovernanceAdmitted,
        DiagnosticDetailV5::ProviderKeySelected(ProviderKeySelectedDetailV1 {
            strategy: ProviderKeySelectionStrategyV1::Queue,
            eligible_count: 1,
            provider_key_id: 1,
        }),
        DiagnosticDetailV5::BillingDecision(BillingDecisionDetailV1 {
            reason: BillingDiagnosticReasonV1::ModelFree,
        }),
        DiagnosticDetailV5::PatchEvaluated(patch_evaluated()),
        DiagnosticDetailV5::UsageObservationDegraded(UsageObservationDegradedDetailV1 {
            reason: UsageIssueReason::ALL[0],
            affected_fields: UsageFieldSet::from_field(UsageField::ALL[0]),
        }),
    ] {
        assert!(timeline(vec![event(1, detail.clone())]).is_ok());
        let events = vec![event(1, detail.clone()), event(2, detail)];
        assert_eq!(
            timeline(events.clone()),
            Err(DiagnosticTimelineError::InvalidCollection)
        );
        assert!(
            decode_value(
                &serde_json::json!({"schema_version":3,"request_id":REQUEST_ID,"events":events})
            )
            .is_err()
        );
    }
}

#[test]
fn timeline_rejects_patch_detail_overflow_even_under_the_global_event_cap() {
    let events = (0..45)
        .map(|index| {
            event(
                index + 1,
                DiagnosticDetailV5::PatchRuleApplied(applied(index)),
            )
        })
        .collect();
    assert_eq!(
        timeline(events),
        Err(DiagnosticTimelineError::InvalidCollection)
    );
}

#[test]
fn patch_budget_keeps_conflict_priority_and_exact_omission_categories() {
    let mut collector = collector();
    let conflict = PatchConflictDetailV2 {
        lower_variant_id: 1,
        lower_version_id: 11,
        lower_rule_ordinal: 1,
        lower_origin: PatchVariantOriginV2::ProviderBase,
        higher_variant_id: 2,
        higher_version_id: 22,
        higher_rule_ordinal: 1,
        higher_origin: PatchVariantOriginV2::ModelBase,
        placement: RequestPatchPlacement::Body,
        lower_target: DiagnosticTextV1::new("parent"),
        higher_target: DiagnosticTextV1::new("parent.child"),
        target_relation: PatchTargetRelationV1::LowerAncestorOfHigher,
    };
    collector
        .record_patch_details(
            ExecutionStage::Patch,
            7,
            [conflict],
            (0..50).map(applied),
            std::iter::empty(),
        )
        .unwrap();
    let events = collector.into_events();
    assert_eq!(events.len(), MAX_PATCH_DETAIL_EVENTS_V5 + 1);
    assert_eq!(events[0].kind(), DiagnosticEventKindV5::PatchConflict);
    let DiagnosticDetailV5::CollectionTruncated(truncated) = events.last().unwrap().detail() else {
        panic!("missing truncation")
    };
    assert_eq!(truncated.recorded, 44);
    assert_eq!(truncated.observed, 51);
    assert_eq!(truncated.omitted, 7);
    assert_eq!(truncated.omitted_applied, 7);
    assert_eq!(truncated.omitted_conflict, 0);
    assert_eq!(truncated.omitted_overridden, 0);
    assert!(timeline(events).is_ok());
}

#[test]
fn timeline_requires_one_final_truncation_event_with_the_actual_recorded_count() {
    let truncated = |recorded, observed| {
        DiagnosticDetailV5::CollectionTruncated(CollectionTruncatedDetailV1 {
            limit: 128,
            recorded,
            observed,
            omitted: 1,
            omitted_applied: 1,
            omitted_overridden: 0,
            omitted_conflict: 0,
        })
    };
    assert!(timeline(vec![event(1, truncated(0, 1))]).is_ok());
    assert_eq!(
        timeline(vec![event(1, truncated(1, 2))]),
        Err(DiagnosticTimelineError::InvalidCollection)
    );
    assert_eq!(
        timeline(vec![
            event(1, truncated(0, 1)),
            event(2, DiagnosticDetailV5::GovernanceAdmitted)
        ]),
        Err(DiagnosticTimelineError::InvalidCollection)
    );
    let overflow = DiagnosticDetailV5::CollectionTruncated(CollectionTruncatedDetailV1 {
        limit: 128,
        recorded: 1,
        observed: u64::MAX,
        omitted: u64::MAX,
        omitted_applied: 0,
        omitted_overridden: 0,
        omitted_conflict: 0,
    });
    assert!(overflow.validate().is_err());
}

#[test]
fn transform_batch_validation_is_atomic_and_response_segments_are_exclusive() {
    let mut collector = collector();
    let before = collector.clone();
    let mut invalid = full_transform_batch_for_test(TransformSegmentV3::Request);
    let DiagnosticDetailV5::TransformSegmentSummarized(summary) = invalid.last_mut().unwrap()
    else {
        unreachable!()
    };
    summary.issue_group_retained_count = 31;
    assert!(
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                1,
                TransformSegmentV3::Request,
                invalid
            )
            .is_err()
    );
    assert_eq!(collector, before);
    collector
        .record_transform_segment(
            ExecutionStage::Transform,
            1,
            TransformSegmentV3::Request,
            full_transform_batch_for_test(TransformSegmentV3::Request),
        )
        .unwrap();
    collector
        .record_transform_segment(
            ExecutionStage::UpstreamResponse,
            2,
            TransformSegmentV3::StreamResponse,
            full_transform_batch_for_test(TransformSegmentV3::StreamResponse),
        )
        .unwrap();
    let before = collector.clone();
    assert!(
        collector
            .record_transform_segment(
                ExecutionStage::UpstreamResponse,
                3,
                TransformSegmentV3::NonStreamResponse,
                full_transform_batch_for_test(TransformSegmentV3::NonStreamResponse)
            )
            .is_err()
    );
    assert_eq!(collector, before);
    let projected = timeline(collector.into_events())
        .unwrap()
        .transform_projections()
        .unwrap();
    assert_eq!(projected.segments.len(), 2);
    assert_eq!(projected.issues.len(), 64);
}

#[test]
fn decoded_transform_issues_cannot_bypass_batch_order_counts_or_failure_origins() {
    let events: Vec<_> = full_transform_batch_for_test(TransformSegmentV3::Request)
        .into_iter()
        .enumerate()
        .map(|(index, detail)| event(index + 1, detail))
        .collect();
    let good = timeline(events.clone()).unwrap();
    assert_eq!(good.transform_projections().unwrap().issues.len(), 32);
    for (field, value) in [
        ("first_internal_sequence", serde_json::json!(0)),
        ("occurrence_count", serde_json::json!(2)),
        ("failure_origin", serde_json::json!("INTERNAL_INVARIANT")),
    ] {
        let mut forged: serde_json::Value = serde_json::from_str(good.canonical_payload()).unwrap();
        forged["events"][1]["detail"]["detail"][field] = value;
        assert!(decode_value(&forged).is_err());
    }
    let mut out_of_order = events;
    let summary = out_of_order.pop().unwrap();
    out_of_order.insert(0, summary);
    for (index, event) in out_of_order.iter_mut().enumerate() {
        event.set_sequence_for_test(index as u16 + 1);
    }
    assert!(timeline(out_of_order).is_err());
}

#[test]
fn maximum_all_domain_fixture_keeps_both_transform_segments_and_safe_summaries() {
    let secret = "never-include-request-body-or-secret";
    let collector =
        DiagnosticCollectorV5::full_contract_for_test(request_id(), &secret.repeat(100));
    let timeline = timeline(collector.into_events()).unwrap();
    assert!(timeline.events().len() <= MAX_DIAGNOSTIC_EVENTS_V5);
    assert!(timeline.canonical_payload().len() <= MAX_DIAGNOSTIC_PAYLOAD_BYTES);
    assert_eq!(timeline.transform_projections().unwrap().issues.len(), 64);
    for event in timeline.events() {
        assert!(!event.summary().value().contains(secret));
        assert!(event.summary().value().len() <= 512);
    }
    assert_eq!(
        DiagnosticTimelineV3::decode(3, timeline.canonical_payload()).unwrap(),
        timeline
    );
}

#[test]
fn timeline_rejects_interleaved_transform_batches_and_unrelated_decisions_inside_a_batch() {
    let request = full_transform_batch_for_test(TransformSegmentV3::Request);
    let response = full_transform_batch_for_test(TransformSegmentV3::NonStreamResponse);
    let mut interleaved = vec![request[0].clone(), response[0].clone()];
    interleaved.extend_from_slice(&request[1..]);
    interleaved.extend_from_slice(&response[1..]);
    let events = interleaved
        .into_iter()
        .enumerate()
        .map(|(index, detail)| event(index + 1, detail))
        .collect();
    assert!(timeline(events).is_err());
    let mut interrupted = request;
    interrupted.insert(1, DiagnosticDetailV5::GovernanceAdmitted);
    let events = interrupted
        .into_iter()
        .enumerate()
        .map(|(index, detail)| event(index + 1, detail))
        .collect();
    assert!(timeline(events).is_err());
}

#[test]
fn duplicate_or_negative_transform_input_does_not_add_omissions_or_mutate_the_batch() {
    let mut collector = collector();
    let segment = TransformSegmentV3::Request;
    let before = collector.clone();
    assert!(
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                -1,
                segment,
                full_transform_batch_for_test(segment)
            )
            .is_err()
    );
    assert_eq!(collector, before);
    assert!(
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                1,
                segment,
                full_transform_batch_for_test(segment)
            )
            .unwrap()
    );
    let before = collector.clone();
    assert!(
        !collector
            .record_transform_segment(
                ExecutionStage::Transform,
                2,
                segment,
                full_transform_batch_for_test(segment)
            )
            .unwrap()
    );
    assert_eq!(collector, before);
    assert_eq!(collector.into_events().len(), 33);
}

#[test]
fn zero_transform_internal_sequence_is_rejected_even_at_the_first_issue() {
    let mut details = full_transform_batch_for_test(TransformSegmentV3::Request);
    let DiagnosticDetailV5::TransformIssueGrouped(issue) = &mut details[0] else {
        unreachable!()
    };
    issue.first_internal_sequence = 0;
    assert!(details[0].validate().is_err());
    assert!(
        collector()
            .record_transform_segment(
                ExecutionStage::Transform,
                1,
                TransformSegmentV3::Request,
                details
            )
            .is_err()
    );
}

#[test]
fn repeated_patch_layer_is_rejected_without_state_change_and_cannot_enter_decoded_timeline() {
    let detail = DiagnosticDetailV5::PatchLayer(PatchLayerDetailV2 {
        applicability: RequestPatchApplicability::Applicable,
        variant_id: 10,
        version_id: 101,
        origin: PatchVariantOriginV2::ProviderBase,
        status: PatchLayerStatusV1::Effective,
        rule_count: 1,
        enabled: true,
        tombstone: false,
    });
    let mut collector = collector();
    collector
        .try_record(ExecutionStage::Patch, 1, detail.clone())
        .unwrap();
    let before = collector.clone();
    assert!(
        collector
            .try_record(ExecutionStage::Patch, 2, detail.clone())
            .is_err()
    );
    assert_eq!(collector, before);
    assert!(timeline(vec![event(1, detail.clone()), event(2, detail)]).is_err());
}
