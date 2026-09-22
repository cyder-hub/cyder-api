use cyder_domain::request_evidence::{
    TransformAction, TransformFailureOrigin, TransformOutcomeKind,
};
use cyder_transform::{TransformFailure, TransformOutcomeSummary};

use super::{
    DiagnosticDetailV5, DiagnosticValidationError, TransformIssueDetailV3,
    TransformSegmentSummaryDetailV3, TransformSegmentV3,
};

pub(crate) fn project_transform_segment(
    segment: TransformSegmentV3,
    protocols_share_wire_format: bool,
    summary: &TransformOutcomeSummary,
    failure: Option<&TransformFailure>,
) -> Result<Vec<DiagnosticDetailV5>, DiagnosticValidationError> {
    if summary.total_fact_count == 0 {
        return if failure.is_none() {
            Ok(Vec::new())
        } else {
            Err(invalid(
                "transform.failure",
                "cannot enrich an empty Transform summary",
            ))
        };
    }

    let groups = summary.issue_groups_in_sequence();
    if protocols_share_wire_format && groups.is_empty() {
        return Ok(Vec::new());
    }

    let failure_key = failure.map(|failure| {
        let (outcome, action) = failure_disposition(failure.origin);
        (
            failure.phase,
            failure.semantic_unit,
            outcome,
            action,
            failure.reason_code,
        )
    });
    let matching_failure_groups = failure_key.map_or(0, |key| {
        groups
            .iter()
            .filter(|group| {
                (
                    group.key.phase,
                    group.key.semantic_unit,
                    group.key.outcome,
                    group.key.action,
                    group.key.reason_code,
                ) == key
            })
            .count()
    });
    if failure.is_some() && matching_failure_groups != 1 {
        return Err(invalid(
            "transform.failure",
            "must match exactly one retained Reject/Fatal Issue group",
        ));
    }

    let mut details = Vec::with_capacity(groups.len() + 1);
    for group in groups {
        let matches_failure = failure_key.is_some_and(|key| {
            (
                group.key.phase,
                group.key.semantic_unit,
                group.key.outcome,
                group.key.action,
                group.key.reason_code,
            ) == key
        });
        details.push(DiagnosticDetailV5::TransformIssueGrouped(
            TransformIssueDetailV3 {
                segment,
                phase: group.key.phase,
                semantic_unit: group.key.semantic_unit,
                outcome: group.key.outcome,
                action: group.key.action,
                reason_code: group.key.reason_code,
                occurrence_count: group.occurrence_count,
                first_internal_sequence: group.first_internal_sequence,
                failure_origin: matches_failure.then(|| failure.expect("matched failure").origin),
            },
        ));
    }

    let highest_outcome = summary.highest_outcome().ok_or_else(|| {
        invalid(
            "transform.outcome_counts",
            "non-empty summary must have a non-zero outcome count",
        )
    })?;
    let retained_count = u32::try_from(summary.facts.len()).map_err(|_| {
        invalid(
            "transform.internal_retained_count",
            "does not fit the persisted count",
        )
    })?;
    let issue_group_retained_count = u32::try_from(details.len()).map_err(|_| {
        invalid(
            "transform.issue_group_retained_count",
            "does not fit the persisted count",
        )
    })?;
    details.push(DiagnosticDetailV5::TransformSegmentSummarized(
        TransformSegmentSummaryDetailV3 {
            segment,
            total_fact_count: summary.total_fact_count,
            internal_retained_count: retained_count,
            internal_dropped_count: summary.dropped_diagnostic_count,
            issue_group_retained_count,
            omitted_fatal_issue_fact_count: summary.issue_omissions.fatal,
            omitted_reject_issue_fact_count: summary.issue_omissions.reject,
            omitted_major_loss_issue_fact_count: summary.issue_omissions.major_loss,
            omitted_observation_degraded_issue_fact_count: summary
                .issue_omissions
                .observation_degraded,
            omitted_minor_loss_issue_fact_count: summary.issue_omissions.minor_loss,
            passthrough_count: outcome_count(summary, TransformOutcomeKind::Passthrough),
            lossless_count: outcome_count(summary, TransformOutcomeKind::Lossless),
            controlled_loss_minor_count: outcome_count(
                summary,
                TransformOutcomeKind::ControlledLossMinor,
            ),
            controlled_loss_major_count: outcome_count(
                summary,
                TransformOutcomeKind::ControlledLossMajor,
            ),
            explicit_reject_count: outcome_count(summary, TransformOutcomeKind::ExplicitReject),
            fatal_error_count: outcome_count(summary, TransformOutcomeKind::FatalError),
            observation_degraded_count: outcome_count(
                summary,
                TransformOutcomeKind::ObservationDegraded,
            ),
            highest_outcome,
        },
    ));
    Ok(details)
}

fn failure_disposition(origin: TransformFailureOrigin) -> (TransformOutcomeKind, TransformAction) {
    match origin {
        TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability => (
            TransformOutcomeKind::ExplicitReject,
            TransformAction::Reject,
        ),
        TransformFailureOrigin::UpstreamPayload
        | TransformFailureOrigin::TargetEncoding
        | TransformFailureOrigin::InternalInvariant => {
            (TransformOutcomeKind::FatalError, TransformAction::Terminate)
        }
    }
}

fn outcome_count(summary: &TransformOutcomeSummary, outcome: TransformOutcomeKind) -> u64 {
    summary.outcome_counts.get(&outcome).copied().unwrap_or(0)
}

fn invalid(field: &'static str, reason: &'static str) -> DiagnosticValidationError {
    DiagnosticValidationError { field, reason }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cyder_domain::request_evidence::{
        TransformPhase, TransformReasonCode, TransformSemanticUnit,
    };
    use serde_json::json;
    use {
        crate::service::request_evidence::{DiagnosticCollectorV5, RequestRecordId},
        cyder_domain::{
            enums::{DownstreamProtocol, ExecutionStage, UpstreamProtocol},
            id::IdGenerator,
        },
        cyder_transform::{
            TransformContext, TransformDiagnosticCollector, TransformDiagnosticFact,
            transform_request_data,
        },
    };

    use super::*;

    const REQUEST_ID: &str = "7f78cf4b-15cf-4e1d-aa92-5226d5286077";

    fn summary(
        outcome: TransformOutcomeKind,
        action: TransformAction,
        repetitions: usize,
    ) -> TransformOutcomeSummary {
        let mut collector = TransformDiagnosticCollector::default();
        for _ in 0..repetitions {
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::RequestEnvelope,
                outcome,
                action,
                reason_code: TransformReasonCode::LosslessConversion,
                safe_summary: None,
            });
        }
        collector.into_summary()
    }

    #[test]
    fn transform_failure_from_package_projects_to_application_details() {
        let context = TransformContext::new(Arc::new(IdGenerator::new(0)));
        let failure = transform_request_data(
            &context,
            json!({
                "model": "gpt-4.1",
                "messages": [{"role": "alien", "content": "hello"}]
            }),
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("unknown downstream role must fail in the transform package");

        let details = project_transform_segment(
            TransformSegmentV3::Request,
            false,
            &failure.summary,
            Some(&failure),
        )
        .expect("application projection must accept the transform failure facts");

        let DiagnosticDetailV5::TransformIssueGrouped(issue) = &details[0] else {
            panic!("transform failure must project an Issue first")
        };
        assert_eq!(issue.failure_origin, Some(failure.origin));
        assert!(matches!(
            details.last(),
            Some(DiagnosticDetailV5::TransformSegmentSummarized(_))
        ));
    }

    #[test]
    fn same_wire_normal_is_sparse_and_cross_wire_emits_only_summary() {
        let summary = summary(TransformOutcomeKind::Lossless, TransformAction::Send, 3);
        assert!(
            project_transform_segment(TransformSegmentV3::Request, true, &summary, None)
                .unwrap()
                .is_empty()
        );

        let details =
            project_transform_segment(TransformSegmentV3::Request, false, &summary, None).unwrap();
        assert_eq!(details.len(), 1);
        let DiagnosticDetailV5::TransformSegmentSummarized(detail) = &details[0] else {
            panic!("cross-wire normal segment must end in a Summary")
        };
        assert_eq!(detail.lossless_count, 3);
        assert_eq!(detail.issue_group_retained_count, 0);
    }

    #[test]
    fn issue_is_grouped_before_summary_and_repeated_segment_is_ignored() {
        let summary = summary(
            TransformOutcomeKind::ControlledLossMajor,
            TransformAction::Drop,
            40,
        );
        let details =
            project_transform_segment(TransformSegmentV3::Request, true, &summary, None).unwrap();
        assert_eq!(details.len(), 2);
        let DiagnosticDetailV5::TransformIssueGrouped(issue) = &details[0] else {
            panic!("Issue must precede Summary")
        };
        assert_eq!(issue.occurrence_count, 40);
        let mut collector = DiagnosticCollectorV5::new(RequestRecordId::parse(REQUEST_ID).unwrap());
        assert!(
            collector
                .record_transform_segment(
                    ExecutionStage::Transform,
                    4,
                    TransformSegmentV3::Request,
                    details.clone(),
                )
                .unwrap()
        );
        assert!(
            !collector
                .record_transform_segment(
                    ExecutionStage::Transform,
                    5,
                    TransformSegmentV3::Request,
                    details,
                )
                .unwrap()
        );
        assert_eq!(collector.into_events().len(), 2);
    }

    #[test]
    fn same_wire_observation_degraded_emits_issue_and_summary() {
        let summary = summary(
            TransformOutcomeKind::ObservationDegraded,
            TransformAction::PassThrough,
            1,
        );
        let details =
            project_transform_segment(TransformSegmentV3::Request, true, &summary, None).unwrap();
        assert_eq!(details.len(), 2);
        let DiagnosticDetailV5::TransformSegmentSummarized(summary) = &details[1] else {
            panic!("degraded segment must end in Summary")
        };
        assert_eq!(summary.observation_degraded_count, 1);
        assert_eq!(
            summary.highest_outcome,
            TransformOutcomeKind::ObservationDegraded
        );
    }

    #[test]
    fn failure_enriches_exact_matching_control_issue() {
        let summary = summary(
            TransformOutcomeKind::ExplicitReject,
            TransformAction::Reject,
            2,
        );
        let failure = TransformFailure {
            request_validation: None,
            origin: TransformFailureOrigin::DownstreamInput,
            phase: TransformPhase::RequestEncode,
            semantic_unit: TransformSemanticUnit::RequestEnvelope,
            reason_code: TransformReasonCode::LosslessConversion,
            summary: summary.clone(),
        };
        let details =
            project_transform_segment(TransformSegmentV3::Request, true, &summary, Some(&failure))
                .unwrap();
        let DiagnosticDetailV5::TransformIssueGrouped(issue) = &details[0] else {
            panic!("failure must enrich an Issue")
        };
        assert_eq!(
            issue.failure_origin,
            Some(TransformFailureOrigin::DownstreamInput)
        );
    }

    #[test]
    fn failure_without_matching_control_issue_is_rejected() {
        let summary = summary(
            TransformOutcomeKind::ControlledLossMinor,
            TransformAction::Drop,
            1,
        );
        let failure = TransformFailure {
            request_validation: None,
            origin: TransformFailureOrigin::TargetEncoding,
            phase: TransformPhase::RequestEncode,
            semantic_unit: TransformSemanticUnit::RequestEnvelope,
            reason_code: TransformReasonCode::TargetEncodeFailed,
            summary: summary.clone(),
        };
        assert!(
            project_transform_segment(TransformSegmentV3::Request, true, &summary, Some(&failure),)
                .is_err()
        );
    }
}
