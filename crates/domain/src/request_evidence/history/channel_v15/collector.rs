use super::{contract::*, detail::*};

pub(super) fn validate_transform_batch(
    segment: TransformSegmentV3,
    details: &[DiagnosticDetailV4],
) -> Result<(), DiagnosticValidationError> {
    if details.is_empty() || details.len() > MAX_TRANSFORM_EVENTS_PER_SEGMENT_V4 {
        return Err(invalid("transform.batch", "must contain one to 34 events"));
    }
    let Some(DiagnosticDetailV4::TransformSegmentSummarized(summary)) = details.last() else {
        return Err(invalid(
            "transform.batch",
            "Segment Summary must be the final event",
        ));
    };
    if summary.segment != segment {
        return Err(invalid(
            "transform.segment",
            "batch and Segment Summary do not match",
        ));
    }
    summary.validate()?;

    let mut issue_occurrences = 0_u64;
    let mut previous_sequence = None;
    let mut failure_origin_count = 0_usize;
    for detail in &details[..details.len() - 1] {
        let DiagnosticDetailV4::TransformIssueGrouped(issue) = detail else {
            return Err(invalid(
                "transform.batch",
                "only grouped Issues may precede Segment Summary",
            ));
        };
        issue.validate()?;
        if issue.segment != segment {
            return Err(invalid(
                "transform.segment",
                "Issue and batch segment do not match",
            ));
        }
        if previous_sequence.is_some_and(|value| value >= issue.first_internal_sequence) {
            return Err(invalid(
                "transform.issue.first_internal_sequence",
                "Issues must be ordered by first internal sequence",
            ));
        }
        previous_sequence = Some(issue.first_internal_sequence);
        issue_occurrences = issue_occurrences.saturating_add(issue.occurrence_count);
        failure_origin_count += usize::from(issue.failure_origin.is_some());
    }
    if failure_origin_count > 1 {
        return Err(invalid(
            "transform.issue.failure_origin",
            "at most one Issue per segment may carry failure origin",
        ));
    }
    if usize::try_from(summary.issue_group_retained_count).ok() != Some(details.len() - 1) {
        return Err(invalid(
            "transform.issue_group_retained_count",
            "must equal the grouped Issue event count",
        ));
    }
    let critical_fact_count = summary
        .controlled_loss_minor_count
        .saturating_add(summary.controlled_loss_major_count)
        .saturating_add(summary.explicit_reject_count)
        .saturating_add(summary.fatal_error_count)
        .saturating_add(summary.observation_degraded_count);
    if issue_occurrences.saturating_add(summary.omitted_issue_fact_count()) != critical_fact_count {
        return Err(invalid(
            "transform.issue_counts",
            "retained occurrences plus omissions must equal critical outcome facts",
        ));
    }
    Ok(())
}
