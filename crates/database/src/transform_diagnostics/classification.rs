use cyder_domain::request_evidence::{
    TransformAction, TransformFailureOrigin, TransformProjectionOutcome, TransformReasonCode,
    TransformSegmentV3,
};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TransformDiagnosticFilters {
    pub(crate) outcome: Option<TransformProjectionOutcome>,
    pub(crate) segment: Option<TransformSegmentV3>,
    pub(crate) issue_outcome: Option<TransformProjectionOutcome>,
    pub(crate) action: Option<TransformAction>,
    pub(crate) reason_code: Option<TransformReasonCode>,
    pub(crate) failure_origin: Option<TransformFailureOrigin>,
    pub(crate) failure_origin_is_null: Option<bool>,
}

impl TransformDiagnosticFilters {
    const fn has_issue_filter(self) -> bool {
        self.issue_outcome.is_some()
            || self.action.is_some()
            || self.reason_code.is_some()
            || self.failure_origin.is_some()
            || self.failure_origin_is_null.is_some()
    }
}

fn quoted(value: &str) -> String {
    assert!(
        value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte == b'_'),
        "Transform diagnostic SQL enum must be canonical"
    );
    format!("'{value}'")
}

fn evidence_value(value: &str) -> String {
    value.to_ascii_uppercase()
}

const fn projected_segment(segment: TransformSegmentV3) -> &'static str {
    match segment {
        TransformSegmentV3::Request => "REQUEST",
        TransformSegmentV3::NonStreamResponse => "RESPONSE",
        TransformSegmentV3::StreamResponse => "STREAM_RESPONSE",
    }
}

pub(crate) fn outcome_severity_case(value_expression: &str) -> String {
    format!(
        "CASE {value_expression}
            WHEN 'EXACT' THEN 0
            WHEN 'LOSSY' THEN 1
            WHEN 'FAILED' THEN 2
            ELSE NULL END"
    )
}

/// SQL expression yielding the frozen projection severity for one segment, or
/// `NULL` when that segment has no final Timeline projection.
pub(crate) fn segment_outcome_severity_expression(
    record_alias: &str,
    segment: TransformSegmentV3,
) -> String {
    let severity = outcome_severity_case("r99_segment.highest_outcome");
    format!(
        "(SELECT {severity}
           FROM request_transform_segment_projection AS r99_segment
          WHERE r99_segment.request_record_id = {record_alias}.record_id
            AND r99_segment.segment = {}
          LIMIT 1)",
        quoted(projected_segment(segment))
    )
}

/// SQL expression yielding the request-level maximum severity from the final
/// Timeline projections, or `NULL` when Transform was not reached.
pub(crate) fn request_outcome_severity_expression(record_alias: &str) -> String {
    let severity = outcome_severity_case("r99_segment.highest_outcome");
    format!(
        "(SELECT MAX({severity})
           FROM request_transform_segment_projection AS r99_segment
          WHERE r99_segment.request_record_id = {record_alias}.record_id)"
    )
}

fn issue_filter_predicate(record_alias: &str, filters: TransformDiagnosticFilters) -> String {
    let mut conditions = vec![format!(
        "r99_issue.request_record_id = {record_alias}.record_id"
    )];
    if let Some(segment) = filters.segment {
        conditions.push(format!(
            "r99_issue.segment = {}",
            quoted(projected_segment(segment))
        ));
    }
    if let Some(outcome) = filters.issue_outcome {
        conditions.push(format!("r99_issue.outcome = {}", quoted(outcome.as_str())));
    }
    if let Some(action) = filters.action {
        conditions.push(format!(
            "r99_issue.action = {}",
            quoted(&evidence_value(action.as_str()))
        ));
    }
    if let Some(reason_code) = filters.reason_code {
        conditions.push(format!(
            "r99_issue.reason_code = {}",
            quoted(&evidence_value(reason_code.as_str()))
        ));
    }
    if let Some(failure_origin) = filters.failure_origin {
        conditions.push(format!(
            "r99_issue.failure_origin = {}",
            quoted(&evidence_value(failure_origin.as_str()))
        ));
    }
    if let Some(is_null) = filters.failure_origin_is_null {
        conditions.push(format!(
            "r99_issue.failure_origin IS {}NULL",
            if is_null { "" } else { "NOT " }
        ));
    }
    format!(
        "EXISTS (
            SELECT 1
              FROM request_transform_issue_projection AS r99_issue
             WHERE {}
             LIMIT 1 OFFSET 0
        )",
        conditions.join(" AND ")
    )
}

pub(crate) fn request_record_filter_predicate(
    record_alias: &str,
    filters: TransformDiagnosticFilters,
) -> Option<String> {
    let mut predicates = Vec::new();
    match (filters.segment, filters.outcome) {
        (Some(segment), Some(outcome)) => predicates.push(format!(
            "{} = {}",
            segment_outcome_severity_expression(record_alias, segment),
            outcome.severity()
        )),
        (Some(segment), None) => predicates.push(format!(
            "{} IS NOT NULL",
            segment_outcome_severity_expression(record_alias, segment)
        )),
        (None, Some(outcome)) => predicates.push(format!(
            "{} = {}",
            request_outcome_severity_expression(record_alias),
            outcome.severity()
        )),
        (None, None) => {}
    }
    if filters.has_issue_filter() {
        predicates.push(issue_filter_predicate(record_alias, filters));
    }
    (!predicates.is_empty()).then(|| predicates.join(" AND "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_filters_share_one_projection_exists() {
        let predicate = request_record_filter_predicate(
            "request_record",
            TransformDiagnosticFilters {
                segment: Some(TransformSegmentV3::Request),
                issue_outcome: Some(TransformProjectionOutcome::Failed),
                action: Some(TransformAction::Reject),
                reason_code: Some(TransformReasonCode::UnsupportedContent),
                failure_origin: Some(TransformFailureOrigin::DownstreamInput),
                ..Default::default()
            },
        )
        .expect("issue filters should build a predicate");
        assert_eq!(predicate.matches("r99_issue.request_record_id").count(), 1);
        assert_eq!(predicate.matches("r99_issue.outcome").count(), 1);
        assert_eq!(predicate.matches("r99_issue.action").count(), 1);
        assert_eq!(predicate.matches("r99_issue.reason_code").count(), 1);
        assert_eq!(predicate.matches("r99_issue.failure_origin").count(), 1);
        assert!(predicate.contains("r99_issue.segment = 'REQUEST'"));
        assert!(predicate.contains("LIMIT 1 OFFSET 0"));
        assert!(!predicate.contains("request_diagnostic_event"));
    }

    #[test]
    fn null_failure_origin_is_an_explicit_issue_predicate() {
        let predicate = request_record_filter_predicate(
            "request_record",
            TransformDiagnosticFilters {
                issue_outcome: Some(TransformProjectionOutcome::Lossy),
                failure_origin_is_null: Some(true),
                ..Default::default()
            },
        )
        .expect("null failure origin should build an issue predicate");
        assert!(predicate.contains("r99_issue.failure_origin IS NULL"));
        assert!(!predicate.contains("r99_issue.failure_origin IS NOT NULL"));
    }

    #[test]
    fn classification_reads_only_final_segment_projections() {
        let expression = request_outcome_severity_expression("request_record");
        for (outcome, severity) in [("EXACT", 0), ("LOSSY", 1), ("FAILED", 2)] {
            assert!(expression.contains(&format!("WHEN '{outcome}' THEN {severity}")));
        }
        assert!(expression.contains("request_transform_segment_projection"));
        assert!(!expression.contains("request_diagnostic_event"));
        assert!(!expression.contains("UNION ALL"));
    }

    #[test]
    fn non_stream_response_uses_terminal_response_value() {
        let expression = segment_outcome_severity_expression(
            "request_record",
            TransformSegmentV3::NonStreamResponse,
        );
        assert!(expression.contains("r99_segment.segment = 'RESPONSE'"));
        assert!(!expression.contains("NON_STREAM_RESPONSE"));
    }
}
