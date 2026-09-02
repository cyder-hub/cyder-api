use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use serde::Serialize;

use cyder_domain::{
    enums::{DownstreamProtocol, UpstreamProtocol},
    request_evidence::{TransformAction, TransformFailureOrigin, TransformReasonCode},
    transform_diagnostics::{TransformDiagnosticOutcome, TransformIssueOutcome},
};

use crate::{
    DbResult,
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

use super::classification::{outcome_severity_case, request_outcome_severity_expression};

pub const TRANSFORM_DIAGNOSTICS_GLOBAL_DATA_QUERY_COUNT: usize = 2;
pub const TRANSFORM_DIAGNOSTICS_SOURCE_DATA_QUERY_COUNT: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransformOutcomeBucket {
    pub outcome: TransformDiagnosticOutcome,
    pub request_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransformIssueAggregate {
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub outcome: TransformIssueOutcome,
    pub action: TransformAction,
    pub reason_code: TransformReasonCode,
    pub failure_origin: Option<TransformFailureOrigin>,
    pub affected_request_count: i64,
    pub occurrence_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransformDiagnosticsGlobalSummary {
    pub scope_request_count: i64,
    pub classified_request_count: i64,
    pub not_reached_request_count: i64,
    pub attention_request_count: i64,
    pub outcomes: Vec<TransformOutcomeBucket>,
    pub top_issues: Vec<TransformIssueAggregate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransformSourceDiagnosticsSignal {
    pub source_id: i64,
    pub scope_request_count: i64,
    pub classified_request_count: i64,
    pub not_reached_request_count: i64,
    pub attention_request_count: i64,
    pub evidence_incomplete_request_count: i64,
    pub highest_attention_outcome: Option<TransformDiagnosticOutcome>,
    pub highest_attention_request_count: i64,
}

#[derive(QueryableByName)]
struct GlobalSummaryRow {
    #[diesel(sql_type = BigInt)]
    scope_request_count: i64,
    #[diesel(sql_type = BigInt)]
    classified_request_count: i64,
    #[diesel(sql_type = BigInt)]
    not_reached_request_count: i64,
    #[diesel(sql_type = BigInt)]
    attention_request_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_0_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_1_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_2_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_3_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_4_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_5_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_6_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_7_count: i64,
    #[diesel(sql_type = BigInt)]
    severity_8_count: i64,
}

#[derive(QueryableByName)]
struct IssueAggregateRow {
    #[diesel(sql_type = Text)]
    downstream_protocol: String,
    #[diesel(sql_type = Nullable<Text>)]
    upstream_protocol: Option<String>,
    #[diesel(sql_type = Text)]
    outcome: String,
    #[diesel(sql_type = Text)]
    action: String,
    #[diesel(sql_type = Text)]
    reason_code: String,
    #[diesel(sql_type = Nullable<Text>)]
    failure_origin: Option<String>,
    #[diesel(sql_type = BigInt)]
    affected_request_count: i64,
    #[diesel(sql_type = BigInt)]
    occurrence_count: i64,
}

#[derive(QueryableByName)]
struct SourceSignalRow {
    #[diesel(sql_type = BigInt)]
    source_id: i64,
    #[diesel(sql_type = BigInt)]
    scope_request_count: i64,
    #[diesel(sql_type = BigInt)]
    classified_request_count: i64,
    #[diesel(sql_type = BigInt)]
    not_reached_request_count: i64,
    #[diesel(sql_type = BigInt)]
    attention_request_count: i64,
    #[diesel(sql_type = BigInt)]
    evidence_incomplete_request_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    highest_attention_severity: Option<i64>,
    #[diesel(sql_type = BigInt)]
    highest_attention_request_count: i64,
}

fn invalid_window() -> PersistenceError {
    PersistenceError::ParamInvalid(Some(
        "Transform diagnostics window must be a non-negative half-open range".to_string(),
    ))
}

fn validate_window(window_start: i64, window_end: i64) -> DbResult<()> {
    if window_start < 0 || window_end <= window_start {
        return Err(invalid_window());
    }
    Ok(())
}

fn integrity(message: impl Into<String>) -> PersistenceError {
    PersistenceError::InternalServerError(Some(message.into()))
}

fn checked_non_negative(value: i64, field: &str) -> DbResult<i64> {
    if value < 0 {
        return Err(integrity(format!("negative Transform diagnostics {field}")));
    }
    Ok(value)
}

fn outcome_from_severity(severity: i64) -> DbResult<TransformDiagnosticOutcome> {
    match severity {
        0 => Ok(TransformDiagnosticOutcome::NotRequired),
        1 => Ok(TransformDiagnosticOutcome::Passthrough),
        2 => Ok(TransformDiagnosticOutcome::Lossless),
        3 => Ok(TransformDiagnosticOutcome::ControlledLossMinor),
        4 => Ok(TransformDiagnosticOutcome::ObservationDegraded),
        5 => Ok(TransformDiagnosticOutcome::EvidenceIncomplete),
        6 => Ok(TransformDiagnosticOutcome::ControlledLossMajor),
        7 => Ok(TransformDiagnosticOutcome::ExplicitReject),
        8 => Ok(TransformDiagnosticOutcome::FatalError),
        _ => Err(integrity("invalid Transform diagnostics severity")),
    }
}

fn parse_downstream_protocol(value: &str) -> DbResult<DownstreamProtocol> {
    match value {
        "OPENAI" => Ok(DownstreamProtocol::Openai),
        "RESPONSES" => Ok(DownstreamProtocol::Responses),
        "ANTHROPIC" => Ok(DownstreamProtocol::Anthropic),
        "GEMINI" => Ok(DownstreamProtocol::Gemini),
        _ => Err(integrity(
            "invalid Transform diagnostics downstream protocol",
        )),
    }
}

fn parse_upstream_protocol(value: &str) -> DbResult<UpstreamProtocol> {
    match value {
        "OPENAI" => Ok(UpstreamProtocol::Openai),
        "RESPONSES" => Ok(UpstreamProtocol::Responses),
        "ANTHROPIC" => Ok(UpstreamProtocol::Anthropic),
        "GEMINI" => Ok(UpstreamProtocol::Gemini),
        _ => Err(integrity("invalid Transform diagnostics upstream protocol")),
    }
}

fn parse_enum<T>(value: &str, field: &str) -> DbResult<T>
where
    T: std::str::FromStr,
{
    value
        .parse()
        .map_err(|_| integrity(format!("invalid Transform diagnostics {field}")))
}

fn classified_cte(window_start: i64, window_end: i64, source_only: bool) -> String {
    let severity = request_outcome_severity_expression("r84_record");
    let source_predicate = if source_only {
        " AND r84_record.source_id IS NOT NULL"
    } else {
        ""
    };
    format!(
        "r84_classified AS MATERIALIZED (
            SELECT r84_record.record_id,
                   r84_record.source_id,
                   {severity} AS severity
              FROM request_record AS r84_record
             WHERE r84_record.received_at >= {window_start}
               AND r84_record.received_at < {window_end}{source_predicate}
        )"
    )
}

pub(crate) fn global_summary_sql(window_start: i64, window_end: i64) -> String {
    let classified = classified_cte(window_start, window_end, false);
    let severity_counts = (0..=8)
        .map(|severity| {
            format!(
                "COALESCE(SUM(CASE WHEN severity = {severity} THEN 1 ELSE 0 END), 0) AS severity_{severity}_count"
            )
        })
        .collect::<Vec<_>>()
        .join(",\n                   ");
    format!(
        "WITH {classified}
         SELECT COUNT(*) AS scope_request_count,
                COALESCE(SUM(CASE WHEN severity IS NOT NULL THEN 1 ELSE 0 END), 0)
                    AS classified_request_count,
                COALESCE(SUM(CASE WHEN severity IS NULL THEN 1 ELSE 0 END), 0)
                    AS not_reached_request_count,
                COALESCE(SUM(CASE WHEN severity BETWEEN 3 AND 8 THEN 1 ELSE 0 END), 0)
                    AS attention_request_count,
                {severity_counts}
           FROM r84_classified"
    )
}

pub(crate) fn top_issues_sql(window_start: i64, window_end: i64) -> String {
    let severity = outcome_severity_case("r84_issue.outcome");
    format!(
        "SELECT CAST(r84_record.downstream_protocol AS TEXT) AS downstream_protocol,
                CAST(r84_record.upstream_protocol AS TEXT) AS upstream_protocol,
                CAST(r84_issue.outcome AS TEXT) AS outcome,
                CAST(r84_issue.action AS TEXT) AS action,
                CAST(r84_issue.reason_code AS TEXT) AS reason_code,
                CAST(r84_issue.failure_origin AS TEXT) AS failure_origin,
                COUNT(DISTINCT r84_record.record_id) AS affected_request_count,
                CAST(SUM(r84_issue.occurrence_count) AS BIGINT) AS occurrence_count
           FROM request_record AS r84_record
           JOIN request_diagnostic_event AS r84_issue_event
             ON r84_issue_event.request_record_id = r84_record.record_id
            AND r84_issue_event.kind = 'TRANSFORM_ISSUE_GROUPED'
           JOIN request_diagnostic_transform_issue AS r84_issue
             ON r84_issue.event_id = r84_issue_event.event_id
          WHERE r84_record.received_at >= {window_start}
            AND r84_record.received_at < {window_end}
          GROUP BY r84_record.downstream_protocol,
                   r84_record.upstream_protocol,
                   r84_issue.outcome,
                   r84_issue.action,
                   r84_issue.reason_code,
                   r84_issue.failure_origin
          ORDER BY affected_request_count DESC,
                   {severity} DESC,
                   CAST(r84_record.downstream_protocol AS TEXT) ASC,
                   CASE WHEN r84_record.upstream_protocol IS NULL THEN 1 ELSE 0 END ASC,
                   CAST(r84_record.upstream_protocol AS TEXT) ASC,
                   CAST(r84_issue.action AS TEXT) ASC,
                   CAST(r84_issue.reason_code AS TEXT) ASC,
                   CASE WHEN r84_issue.failure_origin IS NULL THEN 1 ELSE 0 END ASC,
                   CAST(r84_issue.failure_origin AS TEXT) ASC
          LIMIT 10"
    )
}

pub(crate) fn source_signals_sql(window_start: i64, window_end: i64) -> String {
    let classified = classified_cte(window_start, window_end, true);
    format!(
        "WITH {classified},
         r84_source_summary AS (
            SELECT source_id,
                   COUNT(*) AS scope_request_count,
                   COALESCE(SUM(CASE WHEN severity IS NOT NULL THEN 1 ELSE 0 END), 0)
                       AS classified_request_count,
                   COALESCE(SUM(CASE WHEN severity IS NULL THEN 1 ELSE 0 END), 0)
                       AS not_reached_request_count,
                   COALESCE(SUM(CASE WHEN severity BETWEEN 3 AND 8 THEN 1 ELSE 0 END), 0)
                       AS attention_request_count,
                   COALESCE(SUM(CASE WHEN severity = 5 THEN 1 ELSE 0 END), 0)
                       AS evidence_incomplete_request_count,
                   CAST(MAX(
                       CASE WHEN severity BETWEEN 3 AND 8 THEN severity ELSE NULL END
                   ) AS BIGINT) AS highest_attention_severity
              FROM r84_classified
             GROUP BY source_id
         )
         SELECT r84_summary.source_id,
                r84_summary.scope_request_count,
                r84_summary.classified_request_count,
                r84_summary.not_reached_request_count,
                r84_summary.attention_request_count,
                r84_summary.evidence_incomplete_request_count,
                r84_summary.highest_attention_severity,
                COALESCE(SUM(
                    CASE WHEN r84_classified.severity = r84_summary.highest_attention_severity
                         THEN 1 ELSE 0 END
                ), 0) AS highest_attention_request_count
           FROM r84_source_summary AS r84_summary
           JOIN r84_classified
             ON r84_classified.source_id = r84_summary.source_id
          GROUP BY r84_summary.source_id,
                   r84_summary.scope_request_count,
                   r84_summary.classified_request_count,
                   r84_summary.not_reached_request_count,
                   r84_summary.attention_request_count,
                   r84_summary.evidence_incomplete_request_count,
                   r84_summary.highest_attention_severity
          ORDER BY r84_summary.source_id ASC"
    )
}

impl GlobalSummaryRow {
    fn into_summary(
        self,
        top_issues: Vec<TransformIssueAggregate>,
    ) -> DbResult<TransformDiagnosticsGlobalSummary> {
        let scope_request_count =
            checked_non_negative(self.scope_request_count, "scope request count")?;
        let classified_request_count =
            checked_non_negative(self.classified_request_count, "classified request count")?;
        let not_reached_request_count =
            checked_non_negative(self.not_reached_request_count, "not-reached request count")?;
        let attention_request_count =
            checked_non_negative(self.attention_request_count, "attention request count")?;
        let counts = [
            self.severity_0_count,
            self.severity_1_count,
            self.severity_2_count,
            self.severity_3_count,
            self.severity_4_count,
            self.severity_5_count,
            self.severity_6_count,
            self.severity_7_count,
            self.severity_8_count,
        ];
        for (severity, count) in counts.into_iter().enumerate() {
            checked_non_negative(count, &format!("severity {severity} count"))?;
        }
        let classified_from_buckets = counts.into_iter().try_fold(0_i64, |sum, count| {
            sum.checked_add(count)
                .ok_or_else(|| integrity("Transform diagnostics bucket count overflow"))
        })?;
        let attention_from_buckets = counts[3..=8].iter().try_fold(0_i64, |sum, count| {
            sum.checked_add(*count)
                .ok_or_else(|| integrity("Transform diagnostics attention count overflow"))
        })?;
        if classified_request_count != classified_from_buckets
            || attention_request_count != attention_from_buckets
            || classified_request_count
                .checked_add(not_reached_request_count)
                .ok_or_else(|| integrity("Transform diagnostics scope count overflow"))?
                != scope_request_count
        {
            return Err(integrity(
                "inconsistent Transform diagnostics global counts",
            ));
        }
        let outcomes = TransformDiagnosticOutcome::ALL
            .into_iter()
            .map(|outcome| TransformOutcomeBucket {
                outcome,
                request_count: counts[usize::from(outcome.severity())],
            })
            .collect();
        Ok(TransformDiagnosticsGlobalSummary {
            scope_request_count,
            classified_request_count,
            not_reached_request_count,
            attention_request_count,
            outcomes,
            top_issues,
        })
    }
}

impl IssueAggregateRow {
    fn try_into_aggregate(self) -> DbResult<TransformIssueAggregate> {
        Ok(TransformIssueAggregate {
            downstream_protocol: parse_downstream_protocol(&self.downstream_protocol)?,
            upstream_protocol: self
                .upstream_protocol
                .as_deref()
                .map(parse_upstream_protocol)
                .transpose()?,
            outcome: parse_enum(&self.outcome, "Issue outcome")?,
            action: parse_enum(&self.action, "Issue action")?,
            reason_code: parse_enum(&self.reason_code, "Issue reason code")?,
            failure_origin: self
                .failure_origin
                .as_deref()
                .map(|value| parse_enum(value, "Issue failure origin"))
                .transpose()?,
            affected_request_count: checked_non_negative(
                self.affected_request_count,
                "affected request count",
            )?,
            occurrence_count: checked_non_negative(self.occurrence_count, "occurrence count")?,
        })
    }
}

impl SourceSignalRow {
    fn try_into_signal(self) -> DbResult<TransformSourceDiagnosticsSignal> {
        if self.source_id <= 0 {
            return Err(integrity("invalid Transform diagnostics source id"));
        }
        let scope_request_count =
            checked_non_negative(self.scope_request_count, "source scope request count")?;
        let classified_request_count = checked_non_negative(
            self.classified_request_count,
            "source classified request count",
        )?;
        let not_reached_request_count = checked_non_negative(
            self.not_reached_request_count,
            "source not-reached request count",
        )?;
        let attention_request_count = checked_non_negative(
            self.attention_request_count,
            "source attention request count",
        )?;
        let evidence_incomplete_request_count = checked_non_negative(
            self.evidence_incomplete_request_count,
            "source evidence-incomplete request count",
        )?;
        let highest_attention_request_count = checked_non_negative(
            self.highest_attention_request_count,
            "source highest-attention request count",
        )?;
        if classified_request_count
            .checked_add(not_reached_request_count)
            .ok_or_else(|| integrity("Transform diagnostics source scope count overflow"))?
            != scope_request_count
            || attention_request_count > classified_request_count
            || evidence_incomplete_request_count > attention_request_count
        {
            return Err(integrity(
                "inconsistent Transform diagnostics source counts",
            ));
        }
        let highest_attention_outcome = self
            .highest_attention_severity
            .map(outcome_from_severity)
            .transpose()?;
        if highest_attention_outcome.is_some_and(|outcome| !outcome.is_attention())
            || (highest_attention_outcome.is_none() && highest_attention_request_count != 0)
            || (highest_attention_outcome.is_some() && highest_attention_request_count == 0)
        {
            return Err(integrity(
                "inconsistent Transform diagnostics highest-attention counts",
            ));
        }
        Ok(TransformSourceDiagnosticsSignal {
            source_id: self.source_id,
            scope_request_count,
            classified_request_count,
            not_reached_request_count,
            attention_request_count,
            evidence_incomplete_request_count,
            highest_attention_outcome,
            highest_attention_request_count,
        })
    }
}

pub struct TransformDiagnosticsRepository;

impl TransformDiagnosticsRepository {
    pub async fn global_summary(
        database: &DatabaseRuntime,
        window_start: i64,
        window_end: i64,
    ) -> DbResult<TransformDiagnosticsGlobalSummary> {
        validate_window(window_start, window_end)?;
        let backend = database.backend();
        let summary_sql = global_summary_sql(window_start, window_end);
        let issues_sql = top_issues_sql(window_start, window_end);
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            let summary =
                                diesel_async::RunQueryDsl::get_result::<GlobalSummaryRow>(
                                    diesel::sql_query(summary_sql),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            let top_issues = diesel_async::RunQueryDsl::load::<IssueAggregateRow>(
                                diesel::sql_query(issues_sql),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?
                            .into_iter()
                            .map(IssueAggregateRow::try_into_aggregate)
                            .collect::<DbResult<Vec<_>>>()?;
                            summary.into_summary(top_issues)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn source_signals(
        database: &DatabaseRuntime,
        window_start: i64,
        window_end: i64,
    ) -> DbResult<Vec<TransformSourceDiagnosticsSignal>> {
        validate_window(window_start, window_end)?;
        let sql = source_signals_sql(window_start, window_end);
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::load::<SourceSignalRow>(
                            diesel::sql_query(sql),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                        .into_iter()
                        .map(SourceSignalRow::try_into_signal)
                        .collect()
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_diagnostics_aggregation_sql_is_bounded_and_uses_shared_classifier() {
        let global = global_summary_sql(100, 200);
        assert!(global.contains("r84_classified AS MATERIALIZED"));
        assert!(global.contains("received_at >= 100"));
        assert!(global.contains("received_at < 200"));
        assert_eq!(
            global.matches("FROM request_record AS r84_record").count(),
            1
        );
        assert!(global.contains("SELECT MAX(r84_outcomes.severity)"));

        let issues = top_issues_sql(100, 200);
        assert!(issues.contains("COUNT(DISTINCT r84_record.record_id)"));
        assert!(issues.contains("SUM(r84_issue.occurrence_count)"));
        assert!(issues.contains("LIMIT 10"));
        assert!(
            issues.contains("CASE WHEN r84_record.upstream_protocol IS NULL THEN 1 ELSE 0 END")
        );
        assert!(issues.contains("CASE WHEN r84_issue.failure_origin IS NULL THEN 1 ELSE 0 END"));

        let sources = source_signals_sql(100, 200);
        assert_eq!(
            sources.matches("FROM request_record AS r84_record").count(),
            1
        );
        assert!(sources.contains("r84_record.source_id IS NOT NULL"));
        assert!(sources.contains("GROUP BY source_id"));
    }

    #[test]
    fn transform_diagnostics_checked_mapping_rejects_invalid_counts_and_severity() {
        assert!(outcome_from_severity(-1).is_err());
        assert!(outcome_from_severity(9).is_err());
        assert!(validate_window(-1, 1).is_err());
        assert!(validate_window(1, 1).is_err());
        assert!(validate_window(2, 1).is_err());
    }
}
