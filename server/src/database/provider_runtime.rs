use diesel::prelude::*;
use serde::Serialize;
use std::collections::HashMap;

use crate::database::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::schema::enum_def::{RequestRecordStatus, RequestStreamMode};

#[derive(Queryable, Debug, Clone)]
pub struct RequestRecordEntryForProviderRuntime {
    pub provider_id: i64,
    pub source_id: i64,
    pub received_at: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub stream_mode: RequestStreamMode,
    pub total_duration_ms: i64,
    pub status: RequestRecordStatus,
    pub upstream_http_status: Option<i32>,
    pub estimated_cost_nanos: Option<i64>,
    pub estimated_cost_currency: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProviderRuntimeStatusCodeCount {
    pub status_code: i32,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProviderRuntimeCostAggregate {
    pub currency: String,
    pub amount_nanos: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProviderRuntimeAggregate {
    pub provider_id: i64,
    pub source_id: i64,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub avg_time_to_first_response_body_ms: Option<f64>,
    pub time_to_first_response_body_sample_count: i64,
    pub avg_ttft_ms: Option<f64>,
    pub ttft_sample_count: i64,
    pub avg_total_latency_ms: Option<f64>,
    pub total_latency_sample_count: i64,
    pub last_request_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
    pub status_code_breakdown: Vec<ProviderRuntimeStatusCodeCount>,
    pub total_cost: Vec<ProviderRuntimeCostAggregate>,
}

#[derive(Debug, Default)]
struct ProviderRuntimeAccumulator {
    request_count: i64,
    success_count: i64,
    error_count: i64,
    time_to_first_response_body_sum_ms: i64,
    time_to_first_response_body_count: i64,
    ttft_sum_ms: i64,
    ttft_count: i64,
    total_latency_sum_ms: i64,
    total_latency_count: i64,
    last_request_at: Option<i64>,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    status_code_breakdown: HashMap<i32, i64>,
    total_cost: HashMap<String, i64>,
}

impl ProviderRuntimeAccumulator {
    fn into_aggregate(self, provider_id: i64, source_id: i64) -> ProviderRuntimeAggregate {
        let mut status_code_breakdown = self
            .status_code_breakdown
            .into_iter()
            .map(|(status_code, count)| ProviderRuntimeStatusCodeCount { status_code, count })
            .collect::<Vec<_>>();
        status_code_breakdown.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.status_code.cmp(&b.status_code))
        });

        let mut total_cost = self
            .total_cost
            .into_iter()
            .map(|(currency, amount_nanos)| ProviderRuntimeCostAggregate {
                currency,
                amount_nanos,
            })
            .collect::<Vec<_>>();
        total_cost.sort_by(|a, b| a.currency.cmp(&b.currency));

        ProviderRuntimeAggregate {
            provider_id,
            source_id,
            request_count: self.request_count,
            success_count: self.success_count,
            error_count: self.error_count,
            avg_time_to_first_response_body_ms: average_or_none(
                self.time_to_first_response_body_sum_ms,
                self.time_to_first_response_body_count,
            ),
            time_to_first_response_body_sample_count: self.time_to_first_response_body_count,
            avg_ttft_ms: average_or_none(self.ttft_sum_ms, self.ttft_count),
            ttft_sample_count: self.ttft_count,
            avg_total_latency_ms: average_or_none(
                self.total_latency_sum_ms,
                self.total_latency_count,
            ),
            total_latency_sample_count: self.total_latency_count,
            last_request_at: self.last_request_at,
            last_success_at: self.last_success_at,
            last_error_at: self.last_error_at,
            status_code_breakdown,
            total_cost,
        }
    }
}

fn average_or_none(sum: i64, count: i64) -> Option<f64> {
    if count > 0 {
        Some(sum as f64 / count as f64)
    } else {
        None
    }
}

fn update_latest(target: &mut Option<i64>, candidate: i64) {
    *target = Some(target.map_or(candidate, |current| current.max(candidate)));
}

fn is_success_status(status: &RequestRecordStatus) -> bool {
    matches!(status, RequestRecordStatus::Success)
}

fn is_error_status(status: &RequestRecordStatus) -> bool {
    matches!(
        status,
        RequestRecordStatus::Error | RequestRecordStatus::Cancelled
    )
}

fn positive_duration_ms(start_ms: Option<i64>, end_ms: Option<i64>) -> Option<i64> {
    let (start_ms, end_ms) = (start_ms?, end_ms?);
    let duration = end_ms - start_ms;
    (duration >= 0).then_some(duration)
}

pub fn aggregate_provider_runtime_entries(
    entries: Vec<RequestRecordEntryForProviderRuntime>,
) -> Vec<ProviderRuntimeAggregate> {
    let mut by_source: HashMap<(i64, i64), ProviderRuntimeAccumulator> = HashMap::new();

    for entry in entries {
        let RequestRecordEntryForProviderRuntime {
            provider_id,
            source_id,
            received_at,
            upstream_request_sent_after_ms,
            first_response_body_after_ms,
            first_token_after_ms,
            stream_mode,
            total_duration_ms,
            status,
            upstream_http_status,
            estimated_cost_nanos,
            estimated_cost_currency,
        } = entry;

        let item = by_source.entry((provider_id, source_id)).or_default();
        item.request_count += 1;
        update_latest(&mut item.last_request_at, received_at);

        if is_success_status(&status) {
            item.success_count += 1;
            update_latest(&mut item.last_success_at, received_at);
        } else if is_error_status(&status) {
            item.error_count += 1;
            update_latest(&mut item.last_error_at, received_at);
        }

        if let Some(time_to_first_response_body_ms) =
            positive_duration_ms(upstream_request_sent_after_ms, first_response_body_after_ms)
        {
            item.time_to_first_response_body_sum_ms += time_to_first_response_body_ms;
            item.time_to_first_response_body_count += 1;
        }

        if stream_mode == RequestStreamMode::Streaming {
            if let Some(ttft_ms) =
                positive_duration_ms(upstream_request_sent_after_ms, first_token_after_ms)
            {
                item.ttft_sum_ms += ttft_ms;
                item.ttft_count += 1;
            }
        }

        if let Some(total_latency_ms) = upstream_request_sent_after_ms
            .map(|sent| total_duration_ms - sent)
            .filter(|duration| *duration >= 0)
        {
            item.total_latency_sum_ms += total_latency_ms;
            item.total_latency_count += 1;
        }

        if let Some(http_status) = upstream_http_status {
            *item.status_code_breakdown.entry(http_status).or_default() += 1;
        }

        if let (Some(cost_nanos), Some(currency)) = (estimated_cost_nanos, estimated_cost_currency)
        {
            if cost_nanos > 0 {
                *item.total_cost.entry(currency).or_insert(0) += cost_nanos;
            }
        }
    }

    let mut result = by_source
        .into_iter()
        .map(|((provider_id, source_id), item)| item.into_aggregate(provider_id, source_id))
        .collect::<Vec<_>>();
    result.sort_by_key(|item| (item.provider_id, item.source_id));
    result
}

pub async fn get_provider_runtime_aggregates_in_range(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    provider_id_filter: Option<i64>,
) -> DbResult<Vec<ProviderRuntimeAggregate>> {
    let entries = database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let mut query = request_record::table
                        .filter(request_record::dsl::received_at.ge(start_time_ms))
                        .filter(request_record::dsl::received_at.lt(end_time_ms))
                        .filter(request_record::dsl::provider_id.is_not_null())
                        .filter(request_record::dsl::source_id.is_not_null())
                        .filter(request_record::dsl::upstream_request_sent_after_ms.is_not_null())
                        .into_boxed();
                    if let Some(provider_id) = provider_id_filter {
                        query =
                            query.filter(request_record::dsl::provider_id.eq(Some(provider_id)));
                    }
                    let query = query
                        .select((
                            request_record::dsl::provider_id,
                            request_record::dsl::source_id,
                            request_record::dsl::received_at,
                            request_record::dsl::upstream_request_sent_after_ms,
                            request_record::dsl::first_response_body_after_ms,
                            request_record::dsl::first_token_after_ms,
                            request_record::dsl::stream_mode,
                            request_record::dsl::total_duration_ms,
                            request_record::dsl::status,
                            request_record::dsl::upstream_http_status,
                            request_record::dsl::estimated_cost_nanos,
                            request_record::dsl::estimated_cost_currency,
                        ))
                        .order(request_record::dsl::received_at.asc());
                    let rows = diesel_async::RunQueryDsl::load::<(
                        Option<i64>,
                        Option<i64>,
                        i64,
                        Option<i64>,
                        Option<i64>,
                        Option<i64>,
                        RequestStreamMode,
                        i64,
                        RequestRecordStatus,
                        Option<i32>,
                        Option<i64>,
                        Option<String>,
                    )>(query, &mut **conn)
                    .await?;
                    Ok(rows
                        .into_iter()
                        .filter_map(
                            |(
                                provider_id,
                                source_id,
                                received_at,
                                upstream_request_sent_after_ms,
                                first_response_body_after_ms,
                                first_token_after_ms,
                                stream_mode,
                                total_duration_ms,
                                status,
                                upstream_http_status,
                                estimated_cost_nanos,
                                estimated_cost_currency,
                            )| {
                                provider_id.zip(source_id).map(|(provider_id, source_id)| {
                                    RequestRecordEntryForProviderRuntime {
                                        provider_id,
                                        source_id,
                                        received_at,
                                        upstream_request_sent_after_ms,
                                        first_response_body_after_ms,
                                        first_token_after_ms,
                                        stream_mode,
                                        total_duration_ms,
                                        status,
                                        upstream_http_status,
                                        estimated_cost_nanos,
                                        estimated_cost_currency,
                                    }
                                })
                            },
                        )
                        .collect::<Vec<_>>())
                })
            })
        })
        .await?;
    Ok(aggregate_provider_runtime_entries(entries))
}

#[cfg(test)]
mod tests {
    use super::{
        RequestRecordEntryForProviderRuntime, aggregate_provider_runtime_entries,
        get_provider_runtime_aggregates_in_range,
    };
    use crate::schema::enum_def::{RequestRecordStatus, RequestStreamMode};

    fn entry(
        provider_id: i64,
        received_at: i64,
        upstream_request_sent_after_ms: i64,
        first_chunk_after_ms: Option<i64>,
        total_duration_ms: i64,
        status: RequestRecordStatus,
        estimated_cost_nanos: Option<i64>,
        estimated_cost_currency: Option<&str>,
    ) -> RequestRecordEntryForProviderRuntime {
        RequestRecordEntryForProviderRuntime {
            provider_id,
            source_id: provider_id + 100,
            received_at,
            upstream_request_sent_after_ms: Some(upstream_request_sent_after_ms),
            first_response_body_after_ms: first_chunk_after_ms,
            first_token_after_ms: first_chunk_after_ms,
            stream_mode: RequestStreamMode::Streaming,
            total_duration_ms,
            status,
            upstream_http_status: None,
            estimated_cost_nanos,
            estimated_cost_currency: estimated_cost_currency.map(str::to_string),
        }
    }

    #[test]
    fn provider_runtime_aggregate_returns_empty_for_empty_window() {
        let result = aggregate_provider_runtime_entries(Vec::new());
        assert!(result.is_empty());
    }

    #[test]
    fn provider_runtime_aggregate_computes_counts_latencies_and_costs() {
        let result = aggregate_provider_runtime_entries(vec![
            entry(
                1,
                1_000,
                0,
                Some(50),
                200,
                RequestRecordStatus::Success,
                Some(100),
                Some("USD"),
            ),
            entry(
                1,
                2_000,
                0,
                Some(100),
                400,
                RequestRecordStatus::Error,
                None,
                None,
            ),
            entry(
                1,
                3_000,
                0,
                None,
                0,
                RequestRecordStatus::Cancelled,
                None,
                None,
            ),
        ]);

        let aggregate = result.into_iter().next().expect("provider aggregate");
        assert_eq!(aggregate.provider_id, 1);
        assert_eq!(aggregate.request_count, 3);
        assert_eq!(aggregate.success_count, 1);
        assert_eq!(aggregate.error_count, 2);
        assert_eq!(aggregate.avg_time_to_first_response_body_ms, Some(75.0));
        assert_eq!(aggregate.time_to_first_response_body_sample_count, 2);
        assert_eq!(aggregate.avg_ttft_ms, Some(75.0));
        assert_eq!(aggregate.ttft_sample_count, 2);
        assert_eq!(aggregate.avg_total_latency_ms, Some(200.0));
        assert_eq!(aggregate.total_latency_sample_count, 3);
        assert_eq!(aggregate.last_request_at, Some(3_000));
        assert_eq!(aggregate.last_success_at, Some(1_000));
        assert_eq!(aggregate.last_error_at, Some(3_000));
        assert!(aggregate.status_code_breakdown.is_empty());
        assert_eq!(aggregate.total_cost.len(), 1);
        assert_eq!(aggregate.total_cost[0].currency, "USD");
        assert_eq!(aggregate.total_cost[0].amount_nanos, 100);
    }

    #[test]
    fn provider_runtime_aggregate_keeps_same_provider_sources_isolated() {
        let first = entry(
            7,
            1_000,
            0,
            Some(50),
            200,
            RequestRecordStatus::Success,
            Some(100),
            Some("USD"),
        );
        let mut second = entry(
            7,
            2_000,
            0,
            Some(100),
            400,
            RequestRecordStatus::Error,
            None,
            None,
        );
        second.source_id = 702;

        let mut result = aggregate_provider_runtime_entries(vec![first, second]);
        result.sort_by_key(|item| item.source_id);

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].provider_id, 7);
        assert_eq!(result[0].source_id, 107);
        assert_eq!(result[0].request_count, 1);
        assert_eq!(result[0].success_count, 1);
        assert_eq!(result[0].error_count, 0);
        assert_eq!(result[0].total_cost[0].currency, "USD");
        assert_eq!(result[1].source_id, 702);
        assert_eq!(result[1].request_count, 1);
        assert_eq!(result[1].success_count, 0);
        assert_eq!(result[1].error_count, 1);
        assert!(result[1].total_cost.is_empty());
    }

    #[test]
    fn provider_runtime_aggregate_ignores_negative_latencies() {
        let result = aggregate_provider_runtime_entries(vec![entry(
            1,
            1_000,
            100,
            Some(50),
            50,
            RequestRecordStatus::Success,
            None,
            None,
        )]);

        let aggregate = result.into_iter().next().expect("provider aggregate");
        assert_eq!(aggregate.avg_time_to_first_response_body_ms, None);
        assert_eq!(aggregate.avg_ttft_ms, None);
        assert_eq!(aggregate.avg_total_latency_ms, None);
    }

    #[test]
    fn provider_runtime_aggregate_excludes_ttft_for_non_stream_requests() {
        let mut non_stream = entry(
            1,
            1_000,
            0,
            Some(50),
            200,
            RequestRecordStatus::Success,
            None,
            None,
        );
        non_stream.stream_mode = RequestStreamMode::NonStreaming;

        let aggregate = aggregate_provider_runtime_entries(vec![non_stream])
            .into_iter()
            .next()
            .expect("provider aggregate");
        assert_eq!(aggregate.avg_time_to_first_response_body_ms, Some(50.0));
        assert_eq!(aggregate.avg_ttft_ms, None);
        assert_eq!(aggregate.ttft_sample_count, 0);
    }

    #[test]
    fn provider_runtime_aggregate_counts_zero_duration_samples() {
        let aggregate = aggregate_provider_runtime_entries(vec![entry(
            1,
            1_000,
            0,
            Some(0),
            0,
            RequestRecordStatus::Success,
            None,
            None,
        )])
        .into_iter()
        .next()
        .expect("provider aggregate");

        assert_eq!(aggregate.avg_time_to_first_response_body_ms, Some(0.0));
        assert_eq!(aggregate.time_to_first_response_body_sample_count, 1);
        assert_eq!(aggregate.avg_ttft_ms, Some(0.0));
        assert_eq!(aggregate.ttft_sample_count, 1);
        assert_eq!(aggregate.avg_total_latency_ms, Some(0.0));
        assert_eq!(aggregate.total_latency_sample_count, 1);
    }

    #[test]
    fn provider_runtime_aggregate_groups_multiple_providers() {
        let result = aggregate_provider_runtime_entries(vec![
            entry(
                2,
                2_000,
                0,
                Some(20),
                100,
                RequestRecordStatus::Success,
                None,
                None,
            ),
            entry(
                1,
                1_000,
                0,
                Some(50),
                200,
                RequestRecordStatus::Error,
                None,
                None,
            ),
        ]);

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].provider_id, 1);
        assert_eq!(result[1].provider_id, 2);
    }

    #[tokio::test]
    async fn provider_runtime_db_query_returns_empty_when_no_records_match() {
        let database = crate::database::TestDatabase::new_sqlite_default(
            "provider-runtime-empty-range.sqlite",
        )
        .await;
        let result = get_provider_runtime_aggregates_in_range(
            &database,
            9_000_000_000_000,
            9_000_000_000_100,
            None,
        )
        .await
        .expect("query should succeed");
        assert!(result.is_empty());
    }
}
