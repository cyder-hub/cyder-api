use super::*;

use crate::{
    enums::{DownstreamProtocol, ExecutionStage, RequestPatchOperation, RequestPatchPlacement},
    payload::{BoundedPayload, PayloadKind},
    {
        request_evidence::RequestRecordId,
        usage::{UsageFieldSet, UsageIssueReason},
    },
};

const REQUEST_ID: &str = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";

fn collector() -> DiagnosticCollectorV3 {
    DiagnosticCollectorV3::new(RequestRecordId::parse(REQUEST_ID).unwrap())
}

fn applied(index: usize) -> PatchRuleAppliedDetailV1 {
    PatchRuleAppliedDetailV1 {
        variant_id: 10,
        version_id: 100,
        rule_ordinal: index as u16 + 1,
        origin: PatchVariantOriginV1::SourceBase,
        placement: RequestPatchPlacement::Body,
        target: DiagnosticTextV1::new(&format!("field.{index}")),
        action: RequestPatchOperation::Set,
        application_order: index as u32 + 1,
    }
}

fn overridden(index: usize) -> PatchRuleOverriddenDetailV1 {
    PatchRuleOverriddenDetailV1 {
        variant_id: 20,
        version_id: 200,
        rule_ordinal: index as u16 + 1,
        origin: PatchVariantOriginV1::ModelBase,
        placement: RequestPatchPlacement::Query,
        target: DiagnosticTextV1::new(&format!("query-{index}")),
        action: RequestPatchOperation::Remove,
        effective_variant_id: 21,
        effective_version_id: 210,
        effective_rule_ordinal: 1,
    }
}

fn conflict(index: usize) -> PatchConflictDetailV1 {
    PatchConflictDetailV1 {
        lower_variant_id: 30,
        lower_version_id: 300,
        lower_rule_ordinal: index as u16 + 1,
        lower_origin: PatchVariantOriginV1::SourceBase,
        higher_variant_id: 31,
        higher_version_id: 310,
        higher_rule_ordinal: index as u16 + 1,
        higher_origin: PatchVariantOriginV1::ModelBase,
        placement: RequestPatchPlacement::Body,
        lower_target: DiagnosticTextV1::new("body.parent"),
        higher_target: DiagnosticTextV1::new("body.parent.child"),
        target_relation: PatchTargetRelationV1::LowerAncestorOfHigher,
    }
}

fn acl_allowed() -> DiagnosticDetailV3 {
    DiagnosticDetailV3::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow))
}

fn full_transform_batch(segment: TransformSegmentV3) -> Vec<DiagnosticDetailV3> {
    super::full_transform_batch_for_test(segment)
}

#[test]
fn zero_events_are_valid_and_accepted_events_receive_contiguous_sequence() {
    assert!(collector().into_events().is_empty());

    let mut collector = collector();
    collector
        .try_record(ExecutionStage::Authentication, 4, acl_allowed())
        .unwrap();
    collector
        .try_record(
            ExecutionStage::Capability,
            4,
            DiagnosticDetailV3::SourceSelectionFailed(SourceSelectionFailedDetailV1 {
                mode: SourceSelectionModeV1::Explicit,
                downstream_protocol: DownstreamProtocol::Openai,
                failure: SourceSelectionFailureV1::NoEnabledSource,
                total_count: 2,
                eligible_count: 0,
                protocol_match_count: 0,
            }),
        )
        .unwrap();

    let events = collector.into_events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].sequence(), 1);
    assert_eq!(events[1].sequence(), 2);
    assert_eq!(events[0].occurred_after_ms(), events[1].occurred_after_ms());
    assert_eq!(events[0].request_id().as_str(), REQUEST_ID);
}

#[test]
fn kind_scope_and_detail_are_derived_as_one_sealed_mapping() {
    let mut collector = collector();
    collector
        .try_record(ExecutionStage::Authentication, 1, acl_allowed())
        .unwrap();
    let events = collector.into_events();
    let event = &events[0];

    assert_eq!(event.scope(), DiagnosticScopeV3::ApiKeyAcl);
    assert_eq!(event.kind(), DiagnosticEventKindV3::AclAllowed);
    assert!(matches!(event.detail(), DiagnosticDetailV3::AclAllowed(_)));
    assert_eq!(event.event_schema_version(), 3);
    assert_eq!(event.stage(), ExecutionStage::Authentication);
    assert!(event.summary().value().contains("allowed"));
}

#[test]
fn validation_rejects_mismatched_or_invalid_typed_combinations() {
    let mut invalid_acl = collector();
    let error = invalid_acl
        .try_record(
            ExecutionStage::Authentication,
            0,
            DiagnosticDetailV3::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Deny)),
        )
        .unwrap_err();
    assert_eq!(error.field, "acl.effect");

    let mut invalid_layer = collector();
    let error = invalid_layer
        .try_record(
            ExecutionStage::Patch,
            0,
            DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
                variant_id: 1,
                version_id: 10,
                origin: PatchVariantOriginV1::SourceBase,
                status: PatchLayerStatusV1::Dormant,
                rule_count: 0,
                enabled: false,
                tombstone: false,
            }),
        )
        .unwrap_err();
    assert_eq!(error.field, "patch.enabled");
}

#[test]
fn duplicate_non_patch_decisions_are_rejected_without_fabricating_truncation() {
    let mut collector = collector();
    collector
        .try_record(ExecutionStage::Authentication, 1, acl_allowed())
        .unwrap();
    let error = collector
        .try_record(ExecutionStage::Authentication, 2, acl_allowed())
        .unwrap_err();
    assert_eq!(error.field, "event.scope");

    let events = collector.into_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind(), DiagnosticEventKindV3::AclAllowed);
}

#[test]
fn patch_budget_keeps_conflicts_then_applied_then_overridden_and_reports_exact_omissions() {
    let mut collector = collector();
    collector
        .record_patch_details(
            ExecutionStage::Patch,
            7,
            (0..100).map(conflict),
            (0..100).map(applied),
            (0..100).map(overridden),
        )
        .unwrap();

    let events = collector.into_events();
    assert_eq!(events.len(), MAX_PATCH_DETAIL_EVENTS_V3 + 1);
    assert!(
        events[..MAX_PATCH_DETAIL_EVENTS_V3]
            .iter()
            .all(|event| event.kind() == DiagnosticEventKindV3::PatchConflict)
    );
    let DiagnosticDetailV3::CollectionTruncated(detail) = events.last().unwrap().detail() else {
        panic!("last event must describe truncation")
    };
    assert_eq!(detail.observed, 300);
    assert_eq!(detail.recorded, MAX_PATCH_DETAIL_EVENTS_V3 as u32);
    assert_eq!(detail.omitted, (300 - MAX_PATCH_DETAIL_EVENTS_V3) as u64);
    assert_eq!(
        detail.omitted_conflict,
        (100 - MAX_PATCH_DETAIL_EVENTS_V3) as u64
    );
    assert_eq!(detail.omitted_applied, 100);
    assert_eq!(detail.omitted_overridden, 100);
}

#[test]
fn patch_budget_boundary_reaches_reserved_v3_cap_only_when_truncation_is_required() {
    let mut exact = collector();
    exact
        .record_patch_details(
            ExecutionStage::Patch,
            1,
            std::iter::empty(),
            (0..MAX_PATCH_DETAIL_EVENTS_V3).map(applied),
            std::iter::empty(),
        )
        .unwrap();
    let exact = exact.into_events();
    assert_eq!(exact.len(), MAX_PATCH_DETAIL_EVENTS_V3);
    assert!(
        exact
            .iter()
            .all(|event| event.kind() != DiagnosticEventKindV3::CollectionTruncated)
    );

    let mut overflow = collector();
    overflow
        .record_patch_details(
            ExecutionStage::Patch,
            1,
            std::iter::empty(),
            (0..MAX_PATCH_DETAIL_EVENTS_V3 + 1).map(applied),
            std::iter::empty(),
        )
        .unwrap();
    let overflow = overflow.into_events();
    assert_eq!(overflow.len(), MAX_PATCH_DETAIL_EVENTS_V3 + 1);
    assert_eq!(
        overflow.last().unwrap().kind(),
        DiagnosticEventKindV3::CollectionTruncated
    );
}

#[test]
fn patch_51_and_larger_batches_keep_exact_category_counts() {
    for total in [51usize, 61, 1_024] {
        let mut collector = collector();
        collector
            .record_patch_details(
                ExecutionStage::Patch,
                9,
                std::iter::empty(),
                (0..total).map(applied),
                std::iter::empty(),
            )
            .unwrap();
        let events = collector.into_events();
        let DiagnosticDetailV3::CollectionTruncated(detail) = events.last().unwrap().detail()
        else {
            panic!("overflow must end with truncation")
        };
        assert_eq!(detail.observed, total as u64);
        assert_eq!(detail.recorded, MAX_PATCH_DETAIL_EVENTS_V3 as u32);
        assert_eq!(detail.omitted, (total - MAX_PATCH_DETAIL_EVENTS_V3) as u64);
        assert_eq!(detail.omitted_applied, detail.omitted);
        assert_eq!(detail.omitted_overridden, 0);
        assert_eq!(detail.omitted_conflict, 0);
    }
}

#[test]
fn full_contract_budget_is_partitioned_and_caps_at_128() {
    let mut collector = collector();
    collector
        .try_record(ExecutionStage::Authentication, 1, acl_allowed())
        .unwrap();
    collector
        .try_record(
            ExecutionStage::Capability,
            2,
            DiagnosticDetailV3::SourceSelected(SourceSelectedDetailV1 {
                mode: SourceSelectionModeV1::InheritAll,
                downstream_protocol: DownstreamProtocol::Openai,
                reason: SourceSelectionReasonV1::ProtocolMatch,
                source_id: 1,
                total_count: 1,
                eligible_count: 1,
                protocol_match_count: 1,
            }),
        )
        .unwrap();
    for (reason, field) in UsageIssueReason::ALL
        .into_iter()
        .zip(crate::usage::UsageField::ALL)
    {
        collector
            .try_record(
                ExecutionStage::UpstreamResponse,
                5,
                DiagnosticDetailV3::UsageObservationDegraded(UsageObservationDegradedDetailV1 {
                    reason,
                    affected_fields: UsageFieldSet::from_field(field),
                }),
            )
            .unwrap();
    }
    collector
        .record_transform_segment(
            ExecutionStage::Transform,
            2,
            TransformSegmentV3::Request,
            full_transform_batch(TransformSegmentV3::Request),
        )
        .unwrap();
    collector
        .try_record(
            ExecutionStage::Patch,
            3,
            DiagnosticDetailV3::PatchEvaluated(PatchEvaluatedDetailV1 {
                source_id: 1,
                model_id: Some(1),
                suffix: None,
                executable: true,
                relevant_layer_count: 4,
                applied_count: 247,
                overridden_count: 0,
                conflict_count: 0,
                failure: None,
            }),
        )
        .unwrap();
    for variant_id in 1..=4 {
        collector
            .try_record(
                ExecutionStage::Patch,
                3,
                DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
                    variant_id,
                    version_id: variant_id + 100,
                    origin: PatchVariantOriginV1::SourceBase,
                    status: PatchLayerStatusV1::Effective,
                    rule_count: 1,
                    enabled: true,
                    tombstone: false,
                }),
            )
            .unwrap();
    }
    collector
        .record_patch_details(
            ExecutionStage::Patch,
            3,
            std::iter::empty(),
            (0..247).map(applied),
            std::iter::empty(),
        )
        .unwrap();
    collector
        .try_record(
            ExecutionStage::Governance,
            4,
            DiagnosticDetailV3::GovernanceAdmitted,
        )
        .unwrap();
    collector
        .try_record(
            ExecutionStage::Materialize,
            5,
            DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                strategy: ProviderKeySelectionStrategyV1::Queue,
                eligible_count: 1,
                provider_key_id: 1,
            }),
        )
        .unwrap();
    collector
        .record_transform_segment(
            ExecutionStage::Transform,
            6,
            TransformSegmentV3::StreamResponse,
            full_transform_batch(TransformSegmentV3::StreamResponse),
        )
        .unwrap();

    let events = collector.into_events();
    assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V3 - 2);
    assert_eq!(
        events.last().expect("truncation event").kind(),
        DiagnosticEventKindV3::CollectionTruncated
    );
    assert_eq!(events.last().expect("truncation event").sequence(), 126);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind() == DiagnosticEventKindV3::TransformIssueGrouped)
            .count(),
        64
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| { event.kind() == DiagnosticEventKindV3::TransformSegmentSummarized })
            .count(),
        2
    );
}

#[test]
fn summary_and_patch_text_truncate_at_utf8_boundaries_with_original_sizes() {
    let target = format!("{}界", "x".repeat(MAX_DIAGNOSTIC_TEXT_BYTES_V1 - 1));
    let normalized = DiagnosticTextV1::new(&target);
    assert!(normalized.truncated());
    assert_eq!(normalized.value().len(), MAX_DIAGNOSTIC_TEXT_BYTES_V1 - 1);
    assert_eq!(normalized.original_bytes(), target.len());
    assert!(
        normalized
            .value()
            .is_char_boundary(normalized.value().len())
    );

    let template = format!("{}界", "x".repeat(MAX_DIAGNOSTIC_SUMMARY_BYTES_V1 - 1));
    let summary = DiagnosticSummaryV1::from_template(template.clone());
    assert!(summary.truncated());
    assert_eq!(summary.value().len(), MAX_DIAGNOSTIC_SUMMARY_BYTES_V1 - 1);
    assert_eq!(summary.original_bytes(), template.len());
    assert!(summary.value().is_char_boundary(summary.value().len()));
}

#[test]
fn public_shapes_have_no_payload_secret_value_description_or_raw_error_fields() {
    let public_shape = concat!(
        include_str!("contract.rs"),
        include_str!("detail.rs"),
        include_str!("event.rs"),
        include_str!("collector.rs"),
    );
    for forbidden in [
        "payload_json",
        "context_json",
        "details_json",
        "api_key_value",
        "provider_credential",
        "value_json",
        "failure_reason: String",
        "description: String",
        "raw_error",
    ] {
        assert!(
            !public_shape.contains(forbidden),
            "forbidden field: {forbidden}"
        );
    }
}

#[test]
fn maximum_diagnostic_contract_fits_the_total_payload_budget() {
    let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
    let events = DiagnosticCollectorV3::full_contract_for_test(
        request_id,
        &"界".repeat(MAX_DIAGNOSTIC_TEXT_BYTES_V1),
    )
    .into_events();
    assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V3 - 2);
    let payload = BoundedPayload::try_encode(PayloadKind::Diagnostic, &events).unwrap();
    assert!(payload.len() <= MAX_DIAGNOSTIC_PAYLOAD_BYTES);
}
use crate::request_evidence::TransformSegmentV3;
