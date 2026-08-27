use super::*;
use crate::domain::request_evidence::{
    TransformAction, TransformOutcomeKind, TransformPhase, TransformReasonCode,
    TransformSemanticUnit,
};

#[test]
fn transform_segment_all_typed_fields_round_trip_through_relational_row() {
    let detail = DiagnosticDetailV3::TransformSegmentSummarized(TransformSegmentSummaryDetailV3 {
        segment: TransformSegmentV3::StreamResponse,
        total_fact_count: 7,
        internal_retained_count: 2,
        internal_dropped_count: 5,
        issue_group_retained_count: 1,
        omitted_fatal_issue_fact_count: 11,
        omitted_reject_issue_fact_count: 12,
        omitted_major_loss_issue_fact_count: 13,
        omitted_observation_degraded_issue_fact_count: 14,
        omitted_minor_loss_issue_fact_count: 15,
        passthrough_count: 1,
        lossless_count: 1,
        controlled_loss_minor_count: 1,
        controlled_loss_major_count: 1,
        explicit_reject_count: 1,
        fatal_error_count: 1,
        observation_degraded_count: 1,
        highest_outcome: TransformOutcomeKind::FatalError,
    });
    let MappedRequestDiagnosticDetail::TransformSegment(row) =
        map_detail(&detail).expect("valid Transform segment should map")
    else {
        panic!("Transform segment mapped to the wrong relational family");
    };
    let persisted = RequestDiagnosticTransformSegmentRow {
        event_id: 41,
        segment: row.segment,
        total_fact_count: row.total_fact_count,
        internal_retained_count: row.internal_retained_count,
        internal_dropped_count: row.internal_dropped_count,
        issue_group_retained_count: row.issue_group_retained_count,
        omitted_fatal_issue_fact_count: row.omitted_fatal_issue_fact_count,
        omitted_reject_issue_fact_count: row.omitted_reject_issue_fact_count,
        omitted_major_loss_issue_fact_count: row.omitted_major_loss_issue_fact_count,
        omitted_observation_degraded_issue_fact_count: row
            .omitted_observation_degraded_issue_fact_count,
        omitted_minor_loss_issue_fact_count: row.omitted_minor_loss_issue_fact_count,
        passthrough_count: row.passthrough_count,
        lossless_count: row.lossless_count,
        controlled_loss_minor_count: row.controlled_loss_minor_count,
        controlled_loss_major_count: row.controlled_loss_major_count,
        explicit_reject_count: row.explicit_reject_count,
        fatal_error_count: row.fatal_error_count,
        observation_degraded_count: row.observation_degraded_count,
        highest_outcome: row.highest_outcome,
    };
    assert_eq!(reconstruct_transform_segment(persisted).unwrap(), detail);
}

#[test]
fn transform_issue_all_typed_fields_round_trip_and_unknown_enum_fails_closed() {
    let detail = DiagnosticDetailV3::TransformIssueGrouped(TransformIssueDetailV3 {
        segment: TransformSegmentV3::Request,
        phase: TransformPhase::RequestDecode,
        semantic_unit: TransformSemanticUnit::ToolDefinitions,
        outcome: TransformOutcomeKind::ExplicitReject,
        action: TransformAction::Reject,
        reason_code: TransformReasonCode::UnsupportedToolDefinitions,
        occurrence_count: 3,
        first_internal_sequence: 9,
        failure_origin: Some(TransformFailureOrigin::DownstreamInput),
    });
    let MappedRequestDiagnosticDetail::TransformIssue(row) =
        map_detail(&detail).expect("valid Transform Issue should map")
    else {
        panic!("Transform Issue mapped to the wrong relational family");
    };
    let persisted = RequestDiagnosticTransformIssueRow {
        event_id: 42,
        segment: row.segment,
        phase: row.phase,
        semantic_unit: row.semantic_unit,
        outcome: row.outcome,
        action: row.action,
        reason_code: row.reason_code,
        occurrence_count: row.occurrence_count,
        first_internal_sequence: row.first_internal_sequence,
        failure_origin: row.failure_origin,
    };
    assert_eq!(
        reconstruct_transform_issue(persisted.clone()).unwrap(),
        detail
    );

    let mut invalid = persisted;
    invalid.phase = "UNKNOWN".to_string();
    assert_eq!(
        reconstruct_transform_issue(invalid).unwrap_err().reason(),
        "unknown Transform detail enum value"
    );
}
