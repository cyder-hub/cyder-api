use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use cyder_database::{
    metrics::MetricUsageAggregate,
    stat::{UsageStatsGroupBy as DbUsageStatsGroupBy, UsageStatsQueryItem},
};

use super::{MetricsError, MetricsService};

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UsageStatsInterval {
    Minute,
    Hour,
    Day,
    Month,
}

impl UsageStatsInterval {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Minute => "minute",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Month => "month",
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UsageStatsGroupBy {
    Provider,
    Model,
    ApiKey,
}

impl UsageStatsGroupBy {
    const fn to_database_group_by(self) -> DbUsageStatsGroupBy {
        match self {
            Self::Provider => DbUsageStatsGroupBy::Provider,
            Self::Model => DbUsageStatsGroupBy::Model,
            Self::ApiKey => DbUsageStatsGroupBy::ApiKey,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UsageStatsMetric {
    KnownInputTokenLowerBound,
    TokenOutputKnownSum,
    ReasoningOutputTokensKnownSum,
    KnownTokenLowerBound,
    RequestCount,
    SuccessRate,
    AvgLatency,
    AvgTimeToFirstResponseBody,
    AvgTtft,
    ErrorCount,
}

#[derive(Debug, Clone, Copy)]
pub struct UsageStatsReadParams {
    pub start_time: i64,
    pub end_time: i64,
    pub interval: UsageStatsInterval,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub provider_credential_id: Option<i64>,
    pub group_by: UsageStatsGroupBy,
    pub metric: UsageStatsMetric,
    pub top_n: usize,
    pub include_others: bool,
}

#[derive(Serialize, Debug, Default, Clone)]
pub struct UsageStatItem {
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub provider_key: Option<String>,
    pub public_name: Option<String>,
    pub upstream_model_name: Option<String>,
    pub api_key_name: Option<String>,
    pub group_key: String,
    pub group_label: String,
    pub group_detail: Option<String>,
    pub usage: MetricUsageAggregate,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub success_rate: Option<f64>,
    pub avg_time_to_first_response_body_ms: Option<f64>,
    pub time_to_first_response_body_sample_count: i64,
    pub avg_ttft_ms: Option<f64>,
    pub ttft_sample_count: i64,
    pub avg_total_latency_ms: Option<f64>,
    pub total_latency_sample_count: i64,
    pub is_other: bool,
}

#[derive(Serialize, Debug)]
pub struct UsageStatsPeriod {
    pub time: i64,
    pub data: Vec<UsageStatItem>,
}

impl MetricsService {
    pub async fn usage_stats(
        &self,
        params: UsageStatsReadParams,
    ) -> Result<Vec<UsageStatsPeriod>, MetricsError> {
        validate_usage_stats_params(params)?;

        let rows = self
            .usage_stats_aggregates(
                params.start_time,
                params.end_time,
                params.interval.as_str(),
                params.group_by.to_database_group_by(),
                params.provider_id,
                params.model_id,
                params.api_key_id,
                params.provider_credential_id,
            )
            .await?;
        project_usage_stats(rows, params.metric, params.top_n, params.include_others)
    }
}

fn validate_usage_stats_params(params: UsageStatsReadParams) -> Result<(), MetricsError> {
    let time_range_ms = params.end_time - params.start_time;
    let maximum_range_error = match params.interval {
        UsageStatsInterval::Minute if time_range_ms > 180 * 60 * 1_000 => {
            Some("For minute interval, the time range cannot exceed 180 minutes.")
        }
        UsageStatsInterval::Hour if time_range_ms > 168 * 60 * 60 * 1_000 => {
            Some("For hour interval, the time range cannot exceed 168 hours.")
        }
        UsageStatsInterval::Day if time_range_ms > 180 * 24 * 60 * 60 * 1_000 => {
            Some("For day interval, the time range cannot exceed 180 days.")
        }
        _ => None,
    };
    if let Some(message) = maximum_range_error {
        return Err(MetricsError::InvalidInput(Some(message.to_string())));
    }
    if params.start_time >= params.end_time {
        return Err(MetricsError::InvalidInput(Some(
            "startTime must be before endTime".to_string(),
        )));
    }
    if params.top_n == 0 || params.top_n > 20 {
        return Err(MetricsError::InvalidInput(Some(
            "top_n must be between 1 and 20.".to_string(),
        )));
    }
    Ok(())
}

fn project_usage_stats(
    rows: Vec<UsageStatsQueryItem>,
    metric: UsageStatsMetric,
    top_n: usize,
    include_others: bool,
) -> Result<Vec<UsageStatsPeriod>, MetricsError> {
    let rows = rows
        .into_iter()
        .map(|row| (row.time, usage_stat_item_from_query_item(row)))
        .collect::<Vec<_>>();
    let top_group_key_set = top_group_keys(
        &rows
            .iter()
            .map(|(_, item)| item.clone())
            .collect::<Vec<_>>(),
        metric,
        top_n,
    )
    .into_iter()
    .collect::<HashSet<_>>();

    let mut periods = HashMap::<i64, Vec<UsageStatItem>>::new();
    let mut others_by_time = HashMap::<i64, UsageStatItem>::new();
    for (time_bucket, item) in rows {
        if top_group_key_set.contains(&item.group_key) {
            periods.entry(time_bucket).or_default().push(item);
            continue;
        }
        if include_others {
            let entry = others_by_time
                .entry(time_bucket)
                .or_insert_with(|| UsageStatItem {
                    group_key: "__others__".to_string(),
                    group_label: "Others".to_string(),
                    is_other: true,
                    ..Default::default()
                });
            merge_usage_stat_item(entry, &item)?;
        }
    }
    for (time_bucket, other_item) in others_by_time {
        periods.entry(time_bucket).or_default().push(other_item);
    }

    let mut result = periods
        .into_iter()
        .map(|(time, mut data)| {
            data.sort_by(|left, right| left.group_label.cmp(&right.group_label));
            UsageStatsPeriod { time, data }
        })
        .collect::<Vec<_>>();
    result.sort_by_key(|period| period.time);
    Ok(result)
}

fn usage_stat_item_from_query_item(item: UsageStatsQueryItem) -> UsageStatItem {
    UsageStatItem {
        provider_id: item.provider_id,
        model_id: item.model_id,
        api_key_id: item.api_key_id,
        provider_key: item.provider_key,
        public_name: item.public_name,
        upstream_model_name: item.upstream_model_name,
        api_key_name: item.api_key_name,
        group_key: item.group_id.to_string(),
        group_label: item.group_label,
        group_detail: item.group_detail,
        usage: item.usage,
        request_count: item.request_count,
        success_count: item.success_count,
        error_count: item.error_count,
        success_rate: item.success_rate,
        avg_time_to_first_response_body_ms: item.avg_time_to_first_response_body_ms,
        time_to_first_response_body_sample_count: item.time_to_first_response_body_sample_count,
        avg_ttft_ms: item.avg_ttft_ms,
        ttft_sample_count: item.ttft_sample_count,
        avg_total_latency_ms: item.avg_total_latency_ms,
        total_latency_sample_count: item.total_latency_sample_count,
        is_other: false,
    }
}

fn metric_rank_value(item: &UsageStatItem, metric: UsageStatsMetric) -> f64 {
    match metric {
        UsageStatsMetric::KnownInputTokenLowerBound => {
            item.usage.known_input_token_lower_bound as f64
        }
        UsageStatsMetric::TokenOutputKnownSum => item.usage.token_output.known_sum as f64,
        UsageStatsMetric::ReasoningOutputTokensKnownSum => {
            item.usage.reasoning_output_tokens.known_sum as f64
        }
        UsageStatsMetric::KnownTokenLowerBound => item.usage.known_token_lower_bound as f64,
        UsageStatsMetric::RequestCount => item.request_count as f64,
        UsageStatsMetric::SuccessRate => item.success_rate.unwrap_or(0.0),
        UsageStatsMetric::AvgLatency => item.avg_total_latency_ms.unwrap_or(0.0),
        UsageStatsMetric::AvgTimeToFirstResponseBody => {
            item.avg_time_to_first_response_body_ms.unwrap_or(0.0)
        }
        UsageStatsMetric::AvgTtft => item.avg_ttft_ms.unwrap_or(0.0),
        UsageStatsMetric::ErrorCount => item.error_count as f64,
    }
}

fn merge_usage_stat_item(
    target: &mut UsageStatItem,
    item: &UsageStatItem,
) -> Result<(), MetricsError> {
    target.usage.checked_add_assign(&item.usage)?;
    target.request_count += item.request_count;
    target.success_count += item.success_count;
    target.error_count += item.error_count;

    let previous_body_count = target.time_to_first_response_body_sample_count;
    let previous_body_sum =
        target.avg_time_to_first_response_body_ms.unwrap_or(0.0) * previous_body_count as f64;
    target.time_to_first_response_body_sample_count +=
        item.time_to_first_response_body_sample_count;
    target.avg_time_to_first_response_body_ms = average_from_weighted_sum_and_count(
        previous_body_sum
            + item.avg_time_to_first_response_body_ms.unwrap_or(0.0)
                * item.time_to_first_response_body_sample_count as f64,
        target.time_to_first_response_body_sample_count,
    );

    let previous_ttft_count = target.ttft_sample_count;
    let previous_ttft_sum = target.avg_ttft_ms.unwrap_or(0.0) * previous_ttft_count as f64;
    target.ttft_sample_count += item.ttft_sample_count;
    target.avg_ttft_ms = average_from_weighted_sum_and_count(
        previous_ttft_sum + item.avg_ttft_ms.unwrap_or(0.0) * item.ttft_sample_count as f64,
        target.ttft_sample_count,
    );

    let previous_total_count = target.total_latency_sample_count;
    let previous_total_sum =
        target.avg_total_latency_ms.unwrap_or(0.0) * previous_total_count as f64;
    target.total_latency_sample_count += item.total_latency_sample_count;
    target.avg_total_latency_ms = average_from_weighted_sum_and_count(
        previous_total_sum
            + item.avg_total_latency_ms.unwrap_or(0.0) * item.total_latency_sample_count as f64,
        target.total_latency_sample_count,
    );
    target.success_rate = if target.request_count > 0 {
        Some(target.success_count as f64 / target.request_count as f64)
    } else {
        None
    };
    Ok(())
}

fn average_from_weighted_sum_and_count(sum: f64, count: i64) -> Option<f64> {
    (count > 0).then_some(sum / count as f64)
}

pub(crate) fn top_group_keys(
    items: &[UsageStatItem],
    metric: UsageStatsMetric,
    top_n: usize,
) -> Vec<String> {
    #[derive(Default)]
    struct GroupMetricAccumulator {
        score_sum: f64,
        success_count: i64,
        request_count: i64,
        total_latency_sample_count: i64,
        latency_weighted_sum: f64,
        time_to_first_response_body_sample_count: i64,
        time_to_first_response_body_weighted_sum: f64,
        ttft_sample_count: i64,
        ttft_weighted_sum: f64,
    }

    let mut scores = HashMap::<String, GroupMetricAccumulator>::new();
    for item in items {
        let entry = scores.entry(item.group_key.clone()).or_default();
        entry.score_sum += metric_rank_value(item, metric);
        entry.success_count += item.success_count;
        entry.request_count += item.request_count;
        entry.total_latency_sample_count += item.total_latency_sample_count;
        entry.latency_weighted_sum +=
            item.avg_total_latency_ms.unwrap_or(0.0) * item.total_latency_sample_count as f64;
        entry.time_to_first_response_body_sample_count +=
            item.time_to_first_response_body_sample_count;
        entry.time_to_first_response_body_weighted_sum +=
            item.avg_time_to_first_response_body_ms.unwrap_or(0.0)
                * item.time_to_first_response_body_sample_count as f64;
        entry.ttft_sample_count += item.ttft_sample_count;
        entry.ttft_weighted_sum += item.avg_ttft_ms.unwrap_or(0.0) * item.ttft_sample_count as f64;
    }

    let score = |accumulator: &GroupMetricAccumulator| match metric {
        UsageStatsMetric::SuccessRate => average_from_weighted_sum_and_count(
            accumulator.success_count as f64,
            accumulator.request_count,
        )
        .unwrap_or(0.0),
        UsageStatsMetric::AvgLatency => average_from_weighted_sum_and_count(
            accumulator.latency_weighted_sum,
            accumulator.total_latency_sample_count,
        )
        .unwrap_or(0.0),
        UsageStatsMetric::AvgTimeToFirstResponseBody => average_from_weighted_sum_and_count(
            accumulator.time_to_first_response_body_weighted_sum,
            accumulator.time_to_first_response_body_sample_count,
        )
        .unwrap_or(0.0),
        UsageStatsMetric::AvgTtft => average_from_weighted_sum_and_count(
            accumulator.ttft_weighted_sum,
            accumulator.ttft_sample_count,
        )
        .unwrap_or(0.0),
        _ => accumulator.score_sum,
    };

    let mut entries = scores.into_iter().collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        score(&right.1)
            .partial_cmp(&score(&left.1))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.0.cmp(&right.0))
    });
    entries
        .into_iter()
        .take(top_n)
        .map(|(key, _)| key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> UsageStatsReadParams {
        UsageStatsReadParams {
            start_time: 0,
            end_time: 60_000,
            interval: UsageStatsInterval::Minute,
            provider_id: None,
            model_id: None,
            api_key_id: None,
            provider_credential_id: None,
            group_by: UsageStatsGroupBy::Model,
            metric: UsageStatsMetric::RequestCount,
            top_n: 1,
            include_others: true,
        }
    }

    fn usage_row(group_id: i64, label: &str, request_count: i64) -> UsageStatsQueryItem {
        UsageStatsQueryItem {
            time: 1_000,
            group_id,
            provider_id: Some(1),
            model_id: Some(group_id),
            api_key_id: None,
            provider_key: Some("provider".to_string()),
            public_name: Some(label.to_string()),
            upstream_model_name: None,
            api_key_name: None,
            group_label: label.to_string(),
            group_detail: None,
            usage: MetricUsageAggregate::default(),
            request_count,
            success_count: request_count,
            error_count: 0,
            success_rate: Some(1.0),
            avg_time_to_first_response_body_ms: None,
            time_to_first_response_body_sample_count: 0,
            avg_ttft_ms: None,
            ttft_sample_count: 0,
            avg_total_latency_ms: Some(group_id as f64 * 100.0),
            total_latency_sample_count: request_count,
        }
    }

    #[test]
    fn usage_validation_preserves_range_and_top_n_contracts() {
        let mut invalid_range = params();
        invalid_range.start_time = 2;
        invalid_range.end_time = 1;
        assert!(matches!(
            validate_usage_stats_params(invalid_range),
            Err(MetricsError::InvalidInput(Some(message)))
                if message == "startTime must be before endTime"
        ));

        let mut excessive_minute_range = params();
        excessive_minute_range.end_time = 181 * 60 * 1_000;
        assert!(matches!(
            validate_usage_stats_params(excessive_minute_range),
            Err(MetricsError::InvalidInput(Some(message)))
                if message == "For minute interval, the time range cannot exceed 180 minutes."
        ));

        let mut invalid_top_n = params();
        invalid_top_n.top_n = 0;
        assert!(matches!(
            validate_usage_stats_params(invalid_top_n),
            Err(MetricsError::InvalidInput(Some(message)))
                if message == "top_n must be between 1 and 20."
        ));
    }

    #[test]
    fn usage_projection_keeps_top_group_and_merges_others_by_period() {
        let periods = project_usage_stats(
            vec![
                usage_row(1, "highest", 10),
                usage_row(2, "second", 5),
                usage_row(3, "third", 3),
            ],
            UsageStatsMetric::RequestCount,
            1,
            true,
        )
        .expect("usage projection should succeed");

        assert_eq!(periods.len(), 1);
        assert_eq!(periods[0].time, 1_000);
        assert_eq!(periods[0].data.len(), 2);
        let top = periods[0]
            .data
            .iter()
            .find(|item| !item.is_other)
            .expect("top group should remain explicit");
        assert_eq!(top.group_key, "1");
        let others = periods[0]
            .data
            .iter()
            .find(|item| item.is_other)
            .expect("non-top groups should merge into Others");
        assert_eq!(others.request_count, 8);
        assert_eq!(others.success_rate, Some(1.0));
        assert_eq!(others.avg_total_latency_ms, Some(237.5));
        assert_eq!(others.total_latency_sample_count, 8);
    }
}
