use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use serde::Serialize;

use cyder_domain::{
    channel::ChannelApiIdentity,
    enums::{DownstreamProtocol, UpstreamProtocol},
    request_evidence::{
        TransformAction, TransformFailureOrigin, TransformProjectionOutcome, TransformReasonCode,
    },
};

use crate::{
    DbResult,
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

pub const TRANSFORM_DIAGNOSTICS_GLOBAL_DATA_QUERY_COUNT: usize = 2;
pub const TRANSFORM_DIAGNOSTICS_PROVIDER_API_DATA_QUERY_COUNT: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransformOutcomeBucket {
    pub outcome: TransformProjectionOutcome,
    pub request_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransformIssueAggregate {
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub outcome: TransformProjectionOutcome,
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
pub struct TransformProviderApiDiagnosticsSignal {
    pub provider_id: i64,
    pub channel_api: ChannelApiIdentity,
    pub scope_request_count: i64,
    pub classified_request_count: i64,
    pub not_reached_request_count: i64,
    pub attention_request_count: i64,
    pub highest_attention_outcome: Option<TransformProjectionOutcome>,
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
struct ProviderApiSignalRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    channel_type: String,
    #[diesel(sql_type = Text)]
    api_id: String,
    #[diesel(sql_type = BigInt)]
    scope_request_count: i64,
    #[diesel(sql_type = BigInt)]
    classified_request_count: i64,
    #[diesel(sql_type = BigInt)]
    not_reached_request_count: i64,
    #[diesel(sql_type = BigInt)]
    attention_request_count: i64,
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

fn outcome_from_severity(severity: i64) -> DbResult<TransformProjectionOutcome> {
    match severity {
        0 => Ok(TransformProjectionOutcome::Exact),
        1 => Ok(TransformProjectionOutcome::Lossy),
        2 => Ok(TransformProjectionOutcome::Failed),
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

fn parse_projected_outcome(value: &str) -> DbResult<TransformProjectionOutcome> {
    match value {
        "EXACT" => Ok(TransformProjectionOutcome::Exact),
        "LOSSY" => Ok(TransformProjectionOutcome::Lossy),
        "FAILED" => Ok(TransformProjectionOutcome::Failed),
        _ => Err(integrity(
            "invalid Transform diagnostics projected Issue outcome",
        )),
    }
}

fn classified_cte(window_start: i64, window_end: i64, provider_api_only: bool) -> String {
    let api_predicate = if provider_api_only {
        " AND r101_record.provider_id IS NOT NULL AND r101_record.api_id IS NOT NULL"
    } else {
        ""
    };
    format!(
        "r101_classified AS MATERIALIZED (
            SELECT r101_record.record_id,
                   r101_record.provider_id,
                   r101_provider.channel_type,
                   r101_record.api_id,
                   MAX(CASE r101_segment.highest_outcome
                           WHEN 'EXACT' THEN 0
                           WHEN 'LOSSY' THEN 1
                           WHEN 'FAILED' THEN 2
                           ELSE NULL
                       END) AS severity
              FROM request_record AS r101_record
              LEFT JOIN provider_version AS r101_provider
                ON r101_provider.id = r101_record.provider_version_id
               AND r101_provider.provider_id = r101_record.provider_id
              LEFT JOIN request_transform_segment_projection AS r101_segment
                ON r101_segment.request_record_id = r101_record.record_id
             WHERE r101_record.received_at >= {window_start}
               AND r101_record.received_at < {window_end}{api_predicate}
             GROUP BY r101_record.record_id,
                      r101_record.provider_id, r101_provider.channel_type, r101_record.api_id
        )"
    )
}

pub(crate) fn global_summary_sql(window_start: i64, window_end: i64) -> String {
    let classified = classified_cte(window_start, window_end, false);
    let severity_counts = (0..=2)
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
                COALESCE(SUM(CASE WHEN severity BETWEEN 1 AND 2 THEN 1 ELSE 0 END), 0)
                    AS attention_request_count,
                {severity_counts}
           FROM r101_classified"
    )
}

pub(crate) fn top_issues_sql(window_start: i64, window_end: i64) -> String {
    format!(
        "WITH r102_issue_source AS (
            SELECT r102_record.record_id,
                   r102_record.downstream_protocol,
                   CASE r102_record.api_id
                       WHEN 'chat_completions' THEN 'OPENAI'
                       WHEN 'images_generations' THEN 'OPENAI'
                       WHEN 'images_edits' THEN 'OPENAI'
                       WHEN 'embeddings' THEN 'OPENAI'
                       WHEN 'openai_embeddings' THEN 'OPENAI'
                       WHEN 'openai_chat' THEN 'OPENAI'
                       WHEN 'rerank' THEN 'OPENAI'
                       WHEN 'responses' THEN 'RESPONSES'
                       WHEN 'messages' THEN 'ANTHROPIC'
                       WHEN 'generate_content' THEN 'GEMINI'
                       WHEN 'count_tokens' THEN 'GEMINI'
                       ELSE NULL
                   END AS upstream_protocol,
                   r102_issue.outcome,
                   r102_issue.action,
                   r102_issue.reason_code,
                   r102_issue.failure_origin,
                   r102_issue.occurrence_count
              FROM request_record AS r102_record
              JOIN request_transform_issue_projection AS r102_issue
                ON r102_issue.request_record_id = r102_record.record_id
             WHERE r102_record.received_at >= {window_start}
               AND r102_record.received_at < {window_end}
        )
         SELECT CAST(downstream_protocol AS TEXT) AS downstream_protocol,
                CAST(upstream_protocol AS TEXT) AS upstream_protocol,
                CAST(outcome AS TEXT) AS outcome,
                CAST(action AS TEXT) AS action,
                CAST(reason_code AS TEXT) AS reason_code,
                CAST(failure_origin AS TEXT) AS failure_origin,
                COUNT(DISTINCT record_id) AS affected_request_count,
                CAST(SUM(occurrence_count) AS BIGINT) AS occurrence_count
           FROM r102_issue_source
          GROUP BY downstream_protocol,
                   upstream_protocol,
                   outcome,
                   action,
                   reason_code,
                   failure_origin
          ORDER BY affected_request_count DESC,
                   CASE outcome
                       WHEN 'FAILED' THEN 2
                       WHEN 'LOSSY' THEN 1
                       ELSE 0
                   END DESC,
                   CAST(downstream_protocol AS TEXT) ASC,
                   CASE WHEN upstream_protocol IS NULL THEN 1 ELSE 0 END ASC,
                   CAST(upstream_protocol AS TEXT) ASC,
                   CAST(action AS TEXT) ASC,
                   CAST(reason_code AS TEXT) ASC,
                   CASE WHEN failure_origin IS NULL THEN 1 ELSE 0 END ASC,
                   CAST(failure_origin AS TEXT) ASC
          LIMIT 10"
    )
}

pub(crate) fn provider_api_signals_sql(window_start: i64, window_end: i64) -> String {
    let classified = classified_cte(window_start, window_end, true);
    format!(
        "WITH {classified},
         r101_provider_api_summary AS (
            SELECT provider_id, channel_type, api_id,
                   COUNT(*) AS scope_request_count,
                   COALESCE(SUM(CASE WHEN severity IS NOT NULL THEN 1 ELSE 0 END), 0)
                       AS classified_request_count,
                   COALESCE(SUM(CASE WHEN severity IS NULL THEN 1 ELSE 0 END), 0)
                       AS not_reached_request_count,
                   COALESCE(SUM(CASE WHEN severity BETWEEN 1 AND 2 THEN 1 ELSE 0 END), 0)
                       AS attention_request_count,
                   CAST(MAX(
                       CASE WHEN severity BETWEEN 1 AND 2 THEN severity ELSE NULL END
                   ) AS BIGINT) AS highest_attention_severity
              FROM r101_classified
             GROUP BY provider_id, channel_type, api_id
         )
         SELECT r84_summary.provider_id,
                CAST(r84_summary.channel_type AS TEXT) AS channel_type,
                r84_summary.api_id,
                r84_summary.scope_request_count,
                r84_summary.classified_request_count,
                r84_summary.not_reached_request_count,
                r84_summary.attention_request_count,
                r84_summary.highest_attention_severity,
                COALESCE(SUM(
                    CASE WHEN r101_classified.severity = r84_summary.highest_attention_severity
                         THEN 1 ELSE 0 END
                ), 0) AS highest_attention_request_count
           FROM r101_provider_api_summary AS r84_summary
           JOIN r101_classified
             ON r101_classified.provider_id = r84_summary.provider_id
            AND r101_classified.channel_type = r84_summary.channel_type
            AND r101_classified.api_id = r84_summary.api_id
          GROUP BY r84_summary.provider_id, r84_summary.channel_type, r84_summary.api_id,
                   r84_summary.scope_request_count,
                   r84_summary.classified_request_count,
                   r84_summary.not_reached_request_count,
                   r84_summary.attention_request_count,
                   r84_summary.highest_attention_severity
          ORDER BY r84_summary.provider_id ASC, r84_summary.channel_type ASC, r84_summary.api_id ASC"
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
        ];
        for (severity, count) in counts.into_iter().enumerate() {
            checked_non_negative(count, &format!("severity {severity} count"))?;
        }
        let classified_from_buckets = counts.into_iter().try_fold(0_i64, |sum, count| {
            sum.checked_add(count)
                .ok_or_else(|| integrity("Transform diagnostics bucket count overflow"))
        })?;
        let attention_from_buckets = counts[1..=2].iter().try_fold(0_i64, |sum, count| {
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
        let outcomes = TransformProjectionOutcome::ALL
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
            outcome: parse_projected_outcome(&self.outcome)?,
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

impl ProviderApiSignalRow {
    fn try_into_signal(self) -> DbResult<TransformProviderApiDiagnosticsSignal> {
        if self.provider_id <= 0 {
            return Err(integrity("invalid Transform diagnostics provider id"));
        }
        let channel_api: ChannelApiIdentity = serde_json::from_value(serde_json::json!({
            "channel_type": self.channel_type,
            "api_id": self.api_id,
        }))
        .map_err(|_| integrity("invalid Transform diagnostics channel API"))?;
        channel_api
            .definition()
            .map_err(|_| integrity("invalid Transform diagnostics channel API pair"))?;
        let scope_request_count =
            checked_non_negative(self.scope_request_count, "provider API scope request count")?;
        let classified_request_count = checked_non_negative(
            self.classified_request_count,
            "provider API classified request count",
        )?;
        let not_reached_request_count = checked_non_negative(
            self.not_reached_request_count,
            "provider API not-reached request count",
        )?;
        let attention_request_count = checked_non_negative(
            self.attention_request_count,
            "provider API attention request count",
        )?;
        let highest_attention_request_count = checked_non_negative(
            self.highest_attention_request_count,
            "provider API highest-attention request count",
        )?;
        if classified_request_count
            .checked_add(not_reached_request_count)
            .ok_or_else(|| integrity("Transform diagnostics provider API scope count overflow"))?
            != scope_request_count
            || attention_request_count > classified_request_count
        {
            return Err(integrity(
                "inconsistent Transform diagnostics provider API counts",
            ));
        }
        let highest_attention_outcome = self
            .highest_attention_severity
            .map(outcome_from_severity)
            .transpose()?;
        if highest_attention_outcome.is_some_and(|outcome| !outcome.is_attention())
            || highest_attention_request_count > attention_request_count
            || (highest_attention_outcome.is_none() && highest_attention_request_count != 0)
            || (highest_attention_outcome.is_some() && highest_attention_request_count == 0)
        {
            return Err(integrity(
                "inconsistent Transform diagnostics highest-attention counts",
            ));
        }
        Ok(TransformProviderApiDiagnosticsSignal {
            provider_id: self.provider_id,
            channel_api,
            scope_request_count,
            classified_request_count,
            not_reached_request_count,
            attention_request_count,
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

    pub async fn provider_api_signals(
        database: &DatabaseRuntime,
        window_start: i64,
        window_end: i64,
    ) -> DbResult<Vec<TransformProviderApiDiagnosticsSignal>> {
        validate_window(window_start, window_end)?;
        let sql = provider_api_signals_sql(window_start, window_end);
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::load::<ProviderApiSignalRow>(
                            diesel::sql_query(sql),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                        .into_iter()
                        .map(ProviderApiSignalRow::try_into_signal)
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

    fn signal_row(channel_type: &str, api_id: &str) -> ProviderApiSignalRow {
        ProviderApiSignalRow {
            provider_id: 201,
            channel_type: channel_type.into(),
            api_id: api_id.into(),
            scope_request_count: 3,
            classified_request_count: 2,
            not_reached_request_count: 1,
            attention_request_count: 1,
            highest_attention_severity: Some(2),
            highest_attention_request_count: 1,
        }
    }

    #[test]
    fn provider_api_signal_mapping_is_closed_and_checks_attention_counts() {
        use cyder_domain::channel::{ChannelApiId, ChannelType};
        let valid = signal_row("OPENAI", "chat_completions")
            .try_into_signal()
            .unwrap();
        assert_eq!(valid.provider_id, 201);
        assert_eq!(
            valid.channel_api,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            }
        );
        assert_eq!(
            valid.highest_attention_outcome,
            Some(TransformProjectionOutcome::Failed)
        );
        for (channel, api) in [
            ("OPENAI", "messages"),
            ("UNKNOWN", "responses"),
            ("OPENAI", "unknown"),
        ] {
            assert!(signal_row(channel, api).try_into_signal().is_err());
        }
        let mut invalid = signal_row("OPENAI", "responses");
        invalid.provider_id = 0;
        assert!(invalid.try_into_signal().is_err());
        let mut invalid = signal_row("OPENAI", "responses");
        invalid.highest_attention_request_count = 2;
        assert!(invalid.try_into_signal().is_err());
    }

    #[test]
    fn transform_diagnostics_aggregation_sql_is_bounded_and_uses_shared_classifier() {
        let global = global_summary_sql(100, 200);
        assert!(global.contains("r101_classified AS MATERIALIZED"));
        assert!(global.contains("received_at >= 100"));
        assert!(global.contains("received_at < 200"));
        assert_eq!(
            global.matches("FROM request_record AS r101_record").count(),
            1
        );
        assert!(global.contains("request_transform_segment_projection"));
        assert!(!global.contains("request_diagnostic_event"));

        let issues = top_issues_sql(100, 200);
        assert!(issues.contains("COUNT(DISTINCT record_id)"));
        assert!(issues.contains("SUM(occurrence_count)"));
        assert!(issues.contains("request_transform_issue_projection"));
        assert!(issues.contains("CASE r102_record.api_id"));
        assert!(!issues.contains("request_channel_api_snapshot"));
        assert!(!issues.contains("request_diagnostic_transform_issue"));
        assert!(issues.contains("LIMIT 10"));
        assert!(issues.contains("CASE WHEN upstream_protocol IS NULL THEN 1 ELSE 0 END"));
        assert!(issues.contains("CASE WHEN failure_origin IS NULL THEN 1 ELSE 0 END"));

        let apis = provider_api_signals_sql(100, 200);
        assert_eq!(
            apis.matches("FROM request_record AS r101_record").count(),
            1
        );
        assert!(apis.contains("r101_record.api_id IS NOT NULL"));
        assert!(apis.contains("GROUP BY provider_id, channel_type, api_id"));
        assert!(apis.contains("provider_version AS r101_provider"));
        for retired in ["source_id", "provider_credential", "is_deleted"] {
            assert!(
                !apis.contains(retired),
                "must not read current configuration: {retired}"
            );
        }
    }

    #[test]
    fn transform_diagnostics_checked_mapping_rejects_invalid_counts_and_severity() {
        assert!(outcome_from_severity(-1).is_err());
        assert!(outcome_from_severity(3).is_err());
        assert!(validate_window(-1, 1).is_err());
        assert!(validate_window(1, 1).is_err());
        assert!(validate_window(2, 1).is_err());
    }
}
