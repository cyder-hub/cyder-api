use cyder_domain::{
    request_evidence::{
        TransformAction, TransformFailureOrigin, TransformReasonCode, TransformSegmentV3,
    },
    transform_diagnostics::{TransformDiagnosticOutcome, TransformIssueOutcome},
};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TransformDiagnosticFilters {
    pub(crate) outcome: Option<TransformDiagnosticOutcome>,
    pub(crate) segment: Option<TransformSegmentV3>,
    pub(crate) issue_outcome: Option<TransformIssueOutcome>,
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

pub(crate) fn outcome_severity_case(value_expression: &str) -> String {
    format!(
        "CASE {value_expression}
            WHEN 'FATAL_ERROR' THEN 8
            WHEN 'EXPLICIT_REJECT' THEN 7
            WHEN 'CONTROLLED_LOSS_MAJOR' THEN 6
            WHEN 'OBSERVATION_DEGRADED' THEN 4
            WHEN 'CONTROLLED_LOSS_MINOR' THEN 3
            WHEN 'LOSSLESS' THEN 2
            WHEN 'PASSTHROUGH' THEN 1
            ELSE NULL END"
    )
}

fn segment_summary_severity(record_alias: &str, segment: TransformSegmentV3) -> String {
    let severity = outcome_severity_case("r84_segment.highest_outcome");
    format!(
        "(SELECT {severity}
          FROM request_diagnostic_event AS r84_segment_event
          JOIN request_diagnostic_transform_segment AS r84_segment
            ON r84_segment.event_id = r84_segment_event.event_id
         WHERE r84_segment_event.request_record_id = {record_alias}.record_id
           AND r84_segment_event.kind = 'TRANSFORM_SEGMENT_SUMMARIZED'
           AND r84_segment.segment = {}
         ORDER BY r84_segment_event.event_id ASC
         LIMIT 1)",
        quoted(segment.as_str())
    )
}

fn segment_issue_exists(record_alias: &str, segment: TransformSegmentV3) -> String {
    format!(
        "EXISTS (
            SELECT 1
              FROM request_diagnostic_event AS r84_presence_event
              JOIN request_diagnostic_transform_issue AS r84_presence_issue
                ON r84_presence_issue.event_id = r84_presence_event.event_id
             WHERE r84_presence_event.request_record_id = {record_alias}.record_id
               AND r84_presence_event.kind = 'TRANSFORM_ISSUE_GROUPED'
               AND r84_presence_issue.segment = {}
        )",
        quoted(segment.as_str())
    )
}

fn segment_summary_exists(record_alias: &str, segment: TransformSegmentV3) -> String {
    format!(
        "EXISTS (
            SELECT 1
              FROM request_diagnostic_event AS r84_presence_event
              JOIN request_diagnostic_transform_segment AS r84_presence_segment
                ON r84_presence_segment.event_id = r84_presence_event.event_id
             WHERE r84_presence_event.request_record_id = {record_alias}.record_id
               AND r84_presence_event.kind = 'TRANSFORM_SEGMENT_SUMMARIZED'
               AND r84_presence_segment.segment = {}
        )",
        quoted(segment.as_str())
    )
}

fn segment_fact_exists(record_alias: &str, segment: TransformSegmentV3) -> String {
    format!(
        "(({}) OR ({}))",
        segment_summary_exists(record_alias, segment),
        segment_issue_exists(record_alias, segment)
    )
}

fn same_wire(record_alias: &str) -> String {
    format!(
        "({record_alias}.upstream_protocol IS NOT NULL
          AND CAST({record_alias}.downstream_protocol AS TEXT)
              = CAST({record_alias}.upstream_protocol AS TEXT))"
    )
}

fn response_selected(record_alias: &str, segment: TransformSegmentV3) -> String {
    let mode = match segment {
        TransformSegmentV3::Request => unreachable!("request segment is always selected"),
        TransformSegmentV3::NonStreamResponse => "NON_STREAMING",
        TransformSegmentV3::StreamResponse => "STREAMING",
    };
    let other = match segment {
        TransformSegmentV3::Request => unreachable!("request segment has no response peer"),
        TransformSegmentV3::NonStreamResponse => TransformSegmentV3::StreamResponse,
        TransformSegmentV3::StreamResponse => TransformSegmentV3::NonStreamResponse,
    };
    format!(
        "({record_alias}.actual_response_mode = '{mode}'
          OR ({record_alias}.actual_response_mode = 'NOT_FORMED'
              AND {}
              AND NOT {}))",
        segment_fact_exists(record_alias, segment),
        segment_fact_exists(record_alias, other)
    )
}

/// SQL expression yielding the frozen severity for one segment, or `NULL` when
/// the segment was not reached.
pub(crate) fn segment_outcome_severity_expression(
    record_alias: &str,
    segment: TransformSegmentV3,
) -> String {
    let summary = segment_summary_severity(record_alias, segment);
    let issue_exists = segment_issue_exists(record_alias, segment);
    let same_wire = same_wire(record_alias);
    match segment {
        TransformSegmentV3::Request => format!(
            "(CASE
                WHEN {record_alias}.terminal_stage = 'transform'
                     AND {record_alias}.upstream_http_status IS NULL
                     AND NOT ({issue_exists}) THEN 5
                ELSE COALESCE(
                    {summary},
                    CASE
                        WHEN {record_alias}.upstream_protocol IS NULL
                             OR {record_alias}.terminal_stage IN (
                                'receive', 'authentication', 'parse', 'capability'
                             ) THEN NULL
                        WHEN {same_wire} THEN 0
                        ELSE 5
                    END
                )
             END)"
        ),
        TransformSegmentV3::NonStreamResponse | TransformSegmentV3::StreamResponse => {
            let selected = response_selected(record_alias, segment);
            format!(
                "(CASE
                    WHEN NOT ({selected}) THEN NULL
                    WHEN {record_alias}.terminal_stage = 'transform'
                         AND {record_alias}.upstream_http_status BETWEEN 200 AND 299
                         AND NOT ({issue_exists}) THEN 5
                    ELSE COALESCE(
                        {summary},
                        CASE
                            WHEN {record_alias}.terminal_stage = 'connect'
                                 OR {record_alias}.upstream_http_status IS NULL
                                 OR {record_alias}.upstream_http_status NOT BETWEEN 200 AND 299
                                THEN NULL
                            WHEN {same_wire} THEN 0
                            ELSE 5
                        END
                    )
                 END)"
            )
        }
    }
}

/// SQL expression yielding the request-level maximum severity across the three
/// segment classifiers.
pub(crate) fn request_outcome_severity_expression(record_alias: &str) -> String {
    let request = segment_outcome_severity_expression(record_alias, TransformSegmentV3::Request);
    let non_stream =
        segment_outcome_severity_expression(record_alias, TransformSegmentV3::NonStreamResponse);
    let stream =
        segment_outcome_severity_expression(record_alias, TransformSegmentV3::StreamResponse);
    format!(
        "(SELECT MAX(r84_outcomes.severity)
           FROM (
             SELECT {request} AS severity
             UNION ALL SELECT {non_stream} AS severity
             UNION ALL SELECT {stream} AS severity
           ) AS r84_outcomes)"
    )
}

fn issue_filter_predicate(record_alias: &str, filters: TransformDiagnosticFilters) -> String {
    let mut conditions = vec![
        format!("r84_issue_event.request_record_id = {record_alias}.record_id"),
        "r84_issue_event.kind = 'TRANSFORM_ISSUE_GROUPED'".to_string(),
    ];
    if let Some(segment) = filters.segment {
        conditions.push(format!("r84_issue.segment = {}", quoted(segment.as_str())));
    }
    if let Some(outcome) = filters.issue_outcome {
        conditions.push(format!("r84_issue.outcome = {}", quoted(outcome.as_str())));
    }
    if let Some(action) = filters.action {
        conditions.push(format!(
            "r84_issue.action = {}",
            quoted(&evidence_value(action.as_str()))
        ));
    }
    if let Some(reason_code) = filters.reason_code {
        conditions.push(format!(
            "r84_issue.reason_code = {}",
            quoted(&evidence_value(reason_code.as_str()))
        ));
    }
    if let Some(failure_origin) = filters.failure_origin {
        conditions.push(format!(
            "r84_issue.failure_origin = {}",
            quoted(&evidence_value(failure_origin.as_str()))
        ));
    }
    if let Some(is_null) = filters.failure_origin_is_null {
        conditions.push(format!(
            "r84_issue.failure_origin IS {}NULL",
            if is_null { "" } else { "NOT " }
        ));
    }
    format!(
        "EXISTS (
            SELECT 1
              FROM request_diagnostic_event AS r84_issue_event
              JOIN request_diagnostic_transform_issue AS r84_issue
                ON r84_issue.event_id = r84_issue_event.event_id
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
    fn issue_filters_share_one_correlated_exists() {
        let predicate = request_record_filter_predicate(
            "request_record",
            TransformDiagnosticFilters {
                segment: Some(TransformSegmentV3::Request),
                issue_outcome: Some(TransformIssueOutcome::ExplicitReject),
                action: Some(TransformAction::Reject),
                reason_code: Some(TransformReasonCode::UnsupportedContent),
                failure_origin: Some(TransformFailureOrigin::DownstreamInput),
                ..Default::default()
            },
        )
        .expect("issue filters should build a predicate");
        assert_eq!(
            predicate
                .matches("r84_issue_event.request_record_id")
                .count(),
            1
        );
        assert_eq!(predicate.matches("r84_issue.outcome").count(), 1);
        assert_eq!(predicate.matches("r84_issue.action").count(), 1);
        assert_eq!(predicate.matches("r84_issue.reason_code").count(), 1);
        assert_eq!(predicate.matches("r84_issue.failure_origin").count(), 1);
        assert!(predicate.contains("r84_issue.segment = 'REQUEST'"));
        assert!(predicate.contains("LIMIT 1 OFFSET 0"));
    }

    #[test]
    fn null_failure_origin_is_an_explicit_issue_predicate() {
        let predicate = request_record_filter_predicate(
            "request_record",
            TransformDiagnosticFilters {
                issue_outcome: Some(TransformIssueOutcome::ObservationDegraded),
                failure_origin_is_null: Some(true),
                ..Default::default()
            },
        )
        .expect("null failure origin should build an issue predicate");
        assert!(predicate.contains("r84_issue.failure_origin IS NULL"));
        assert!(!predicate.contains("r84_issue.failure_origin IS NOT NULL"));
    }

    #[test]
    fn classification_sql_uses_explicit_severity_and_no_derived_enum_order() {
        let expression = request_outcome_severity_expression("request_record");
        for (outcome, severity) in [
            ("FATAL_ERROR", 8),
            ("EXPLICIT_REJECT", 7),
            ("CONTROLLED_LOSS_MAJOR", 6),
            ("OBSERVATION_DEGRADED", 4),
            ("CONTROLLED_LOSS_MINOR", 3),
            ("LOSSLESS", 2),
            ("PASSTHROUGH", 1),
        ] {
            assert!(expression.contains(&format!("WHEN '{outcome}' THEN {severity}")));
        }
        assert_eq!(expression.matches("UNION ALL").count(), 2);
        assert!(expression.contains("SELECT MAX(r84_outcomes.severity)"));
    }
}
