use diesel::prelude::*;
use serde::Serialize;
use std::collections::HashMap;

use crate::schema::db_enum::{DbRequestRecordStatus, DbRequestStreamMode};
use crate::{
    DbResult,
    metrics::MetricUsageAggregate,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
    usage_fact::UsageFactRepository,
};
use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::enums::{RequestRecordStatus, RequestStreamMode};

mod _postgres_model {
    pub(super) use crate::request_record::_postgres_model::*;
}
mod _sqlite_model {
    pub(super) use crate::request_record::_sqlite_model::*;
}

#[derive(Queryable, Debug, Clone)]
pub struct RequestRecordEntryForProviderRuntime {
    pub record_id: i64,
    pub provider_id: i64,
    pub channel_api: ChannelApiIdentity,
    pub received_at: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub stream_mode: RequestStreamMode,
    pub total_duration_ms: i64,
    pub status: RequestRecordStatus,
    pub upstream_http_status: Option<i32>,
    pub usage: MetricUsageAggregate,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProviderRuntimeStatusCodeCount {
    pub status_code: i32,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProviderRuntimeAggregate {
    pub provider_id: i64,
    pub channel_api: ChannelApiIdentity,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub usage: MetricUsageAggregate,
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
}

#[derive(Debug, Default)]
struct ProviderRuntimeAccumulator {
    request_count: i64,
    success_count: i64,
    error_count: i64,
    usage: MetricUsageAggregate,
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
}

impl ProviderRuntimeAccumulator {
    fn into_aggregate(
        self,
        provider_id: i64,
        channel_api: ChannelApiIdentity,
    ) -> ProviderRuntimeAggregate {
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

        ProviderRuntimeAggregate {
            provider_id,
            channel_api,
            request_count: self.request_count,
            success_count: self.success_count,
            error_count: self.error_count,
            usage: self.usage,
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
) -> DbResult<Vec<ProviderRuntimeAggregate>> {
    let mut by_api: HashMap<(i64, ChannelApiIdentity), ProviderRuntimeAccumulator> = HashMap::new();

    for entry in entries {
        let RequestRecordEntryForProviderRuntime {
            record_id: _,
            provider_id,
            channel_api,
            received_at,
            upstream_request_sent_after_ms,
            first_response_body_after_ms,
            first_token_after_ms,
            stream_mode,
            total_duration_ms,
            status,
            upstream_http_status,
            usage,
        } = entry;

        if provider_id <= 0 || channel_api.definition().is_err() {
            return Err(crate::error::PersistenceError::ParamInvalid(Some(
                "invalid provider runtime API identity".into(),
            )));
        }
        let item = by_api.entry((provider_id, channel_api)).or_default();
        item.request_count += 1;
        item.usage.checked_add_assign(&usage)?;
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
    }

    let mut result = by_api
        .into_iter()
        .map(|((provider_id, channel_api), item)| item.into_aggregate(provider_id, channel_api))
        .collect::<Vec<_>>();
    result.sort_by_key(|item| (item.provider_id, item.channel_api));
    Ok(result)
}

pub async fn get_provider_runtime_aggregates_in_range(
    database: &DatabaseRuntime,
    start_time_ms: i64,
    end_time_ms: i64,
    provider_id_filter: Option<i64>,
) -> DbResult<Vec<ProviderRuntimeAggregate>> {
    let mut entries = database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(
                    connection as conn,
                    models(_postgres_model, _sqlite_model),
                    {
                        let mut query = request_record::table
                            .inner_join(request_record_detail::table)
                            .inner_join(
                                request_channel_api_snapshot::table
                                    .on(request_channel_api_snapshot::dsl::request_record_id
                                        .eq(request_record::dsl::record_id)),
                            )
                            .filter(request_record::dsl::received_at.ge(start_time_ms))
                            .filter(request_record::dsl::received_at.lt(end_time_ms))
                            .filter(request_record::dsl::provider_id.is_not_null())
                            .filter(
                                request_record::dsl::upstream_request_sent_after_ms.is_not_null(),
                            )
                            .into_boxed();
                        if let Some(provider_id) = provider_id_filter {
                            query = query
                                .filter(request_record::dsl::provider_id.eq(Some(provider_id)));
                        }
                        let rows = diesel_async::RunQueryDsl::load::<(
                            (
                                i64,
                                Option<i64>,
                                i64,
                                Option<i64>,
                                Option<i64>,
                                Option<i64>,
                                DbRequestStreamMode,
                                i64,
                                DbRequestRecordStatus,
                                Option<i32>,
                            ),
                            RequestChannelApiSnapshotRowDb,
                        )>(
                            query
                                .select((
                                    (
                                        request_record::dsl::record_id,
                                        request_record::dsl::provider_id,
                                        request_record::dsl::received_at,
                                        request_record::dsl::upstream_request_sent_after_ms,
                                        request_record::dsl::first_response_body_after_ms,
                                        request_record::dsl::first_token_after_ms,
                                        request_record::dsl::stream_mode,
                                        request_record::dsl::total_duration_ms,
                                        request_record::dsl::status,
                                        request_record_detail::dsl::upstream_http_status,
                                    ),
                                    RequestChannelApiSnapshotRowDb::as_select(),
                                ))
                                .order(request_record::dsl::received_at.asc()),
                            &mut **conn,
                        )
                        .await?;
                        rows.into_iter()
                            .map(
                                |(
                                    (
                                        record_id,
                                        provider_id,
                                        received_at,
                                        upstream_request_sent_after_ms,
                                        first_response_body_after_ms,
                                        first_token_after_ms,
                                        stream_mode,
                                        total_duration_ms,
                                        status,
                                        upstream_http_status,
                                    ),
                                    snapshot,
                                )| {
                                    let snapshot = crate::request_record::decode_channel_snapshot(
                                        RequestChannelApiSnapshotRowDb::from_db(snapshot),
                                    )?;
                                    if provider_id != Some(snapshot.identity.provider_id()) {
                                        return Err(crate::error::PersistenceError::DatabaseFatal(
                                            Some("frozen runtime API owner mismatch".into()),
                                        ));
                                    }
                                    Ok(RequestRecordEntryForProviderRuntime {
                                        record_id,
                                        provider_id: snapshot.identity.provider_id(),
                                        channel_api: snapshot.identity.api(),
                                        received_at,
                                        upstream_request_sent_after_ms,
                                        first_response_body_after_ms,
                                        first_token_after_ms,
                                        stream_mode: stream_mode.into(),
                                        total_duration_ms,
                                        status: status.into(),
                                        upstream_http_status,
                                        usage: MetricUsageAggregate::default(),
                                    })
                                },
                            )
                            .collect::<DbResult<Vec<_>>>()
                    }
                )
            })
        })
        .await?;
    let record_ids = entries
        .iter()
        .map(|entry| entry.record_id)
        .collect::<Vec<_>>();
    let usage_facts = UsageFactRepository::load_for_request_records(database, &record_ids).await?;
    for entry in &mut entries {
        entry.usage = MetricUsageAggregate::from_usage_fact(usage_facts.get(&entry.record_id))?;
    }
    aggregate_provider_runtime_entries(entries)
}

#[cfg(test)]
mod tests {
    use super::{
        RequestRecordEntryForProviderRuntime, aggregate_provider_runtime_entries,
        get_provider_runtime_aggregates_in_range,
    };
    use crate::metrics::MetricUsageAggregate;
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
    use cyder_domain::enums::{RequestRecordStatus, RequestStreamMode};

    fn entry(
        provider_id: i64,
        received_at: i64,
        upstream_request_sent_after_ms: i64,
        first_chunk_after_ms: Option<i64>,
        total_duration_ms: i64,
        status: RequestRecordStatus,
    ) -> RequestRecordEntryForProviderRuntime {
        RequestRecordEntryForProviderRuntime {
            record_id: received_at,
            provider_id,
            channel_api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            received_at,
            upstream_request_sent_after_ms: Some(upstream_request_sent_after_ms),
            first_response_body_after_ms: first_chunk_after_ms,
            first_token_after_ms: first_chunk_after_ms,
            stream_mode: RequestStreamMode::Streaming,
            total_duration_ms,
            status,
            upstream_http_status: None,
            usage: MetricUsageAggregate::default(),
        }
    }

    #[test]
    fn provider_runtime_aggregate_returns_empty_for_empty_window() {
        let result = aggregate_provider_runtime_entries(Vec::new()).expect("aggregate");
        assert!(result.is_empty());
    }

    #[test]
    fn provider_runtime_aggregate_computes_counts_and_latencies() {
        let result = aggregate_provider_runtime_entries(vec![
            entry(1, 1_000, 0, Some(50), 200, RequestRecordStatus::Success),
            entry(1, 2_000, 0, Some(100), 400, RequestRecordStatus::Error),
            entry(1, 3_000, 0, None, 0, RequestRecordStatus::Cancelled),
        ])
        .expect("aggregate");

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
    }

    #[test]
    fn provider_runtime_aggregate_keeps_same_provider_apis_isolated() {
        let first = entry(7, 1_000, 0, Some(50), 200, RequestRecordStatus::Success);
        let mut second = entry(7, 2_000, 0, Some(100), 400, RequestRecordStatus::Error);
        second.channel_api.api_id = ChannelApiId::Responses;

        let result = aggregate_provider_runtime_entries(vec![first, second]).expect("aggregate");

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].provider_id, 7);
        assert_eq!(result[0].channel_api.api_id, ChannelApiId::Responses);
        assert_eq!(result[0].request_count, 1);
        assert_eq!(result[0].success_count, 0);
        assert_eq!(result[0].error_count, 1);
        assert_eq!(result[1].channel_api.api_id, ChannelApiId::ChatCompletions);
        assert_eq!(result[1].request_count, 1);
        assert_eq!(result[1].success_count, 1);
        assert_eq!(result[1].error_count, 0);
    }

    #[test]
    fn provider_runtime_aggregate_keeps_same_api_on_different_channels_isolated() {
        let mut first = entry(7, 1_000, 0, Some(50), 200, RequestRecordStatus::Success);
        first.channel_api = ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        };
        let mut second = entry(7, 2_000, 0, Some(100), 400, RequestRecordStatus::Error);
        second.channel_api = ChannelApiIdentity {
            channel_type: ChannelType::AnthropicCompatible,
            api_id: ChannelApiId::Messages,
        };
        let expected = [first.channel_api, second.channel_api];
        let result = aggregate_provider_runtime_entries(vec![first, second]).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].channel_api, expected[0]);
        assert_eq!(result[1].channel_api, expected[1]);
        assert_eq!(result[0].success_count, 1);
        assert_eq!(result[1].error_count, 1);
    }

    #[test]
    fn provider_runtime_aggregate_rejects_an_api_outside_its_channel() {
        let mut invalid = entry(7, 1_000, 0, Some(50), 200, RequestRecordStatus::Success);
        invalid.channel_api.api_id = ChannelApiId::Messages;
        assert!(aggregate_provider_runtime_entries(vec![invalid]).is_err());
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
        )])
        .expect("aggregate");

        let aggregate = result.into_iter().next().expect("provider aggregate");
        assert_eq!(aggregate.avg_time_to_first_response_body_ms, None);
        assert_eq!(aggregate.avg_ttft_ms, None);
        assert_eq!(aggregate.avg_total_latency_ms, None);
    }

    #[test]
    fn provider_runtime_aggregate_excludes_ttft_for_non_stream_requests() {
        let mut non_stream = entry(1, 1_000, 0, Some(50), 200, RequestRecordStatus::Success);
        non_stream.stream_mode = RequestStreamMode::NonStreaming;

        let aggregate = aggregate_provider_runtime_entries(vec![non_stream])
            .expect("aggregate")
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
        )])
        .expect("aggregate")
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
            entry(2, 2_000, 0, Some(20), 100, RequestRecordStatus::Success),
            entry(1, 1_000, 0, Some(50), 200, RequestRecordStatus::Error),
        ])
        .expect("aggregate");

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].provider_id, 1);
        assert_eq!(result[1].provider_id, 2);
    }

    #[test]
    fn provider_runtime_aggregate_merges_usage_without_collapsing_known_zero() {
        let mut known_zero = entry(1, 1_000, 0, Some(10), 20, RequestRecordStatus::Success);
        known_zero.usage.usage_fact_count = 1;
        known_zero.usage.usage_complete_count = 1;
        known_zero.usage.token_output.known_count = 1;

        let mut partial = entry(1, 2_000, 0, Some(10), 20, RequestRecordStatus::Success);
        partial.usage.usage_fact_count = 1;
        partial.usage.usage_partial_count = 1;
        partial.usage.token_usage_gap_count = 1;
        partial.usage.token_uncached_input.known_sum = 7;
        partial.usage.token_uncached_input.known_count = 1;
        partial.usage.known_input_token_lower_bound = 7;
        partial.usage.known_token_lower_bound = 7;

        let aggregate = aggregate_provider_runtime_entries(vec![known_zero, partial])
            .expect("usage should aggregate")
            .into_iter()
            .next()
            .expect("provider aggregate");
        assert_eq!(aggregate.usage.usage_fact_count, 2);
        assert_eq!(aggregate.usage.usage_complete_count, 1);
        assert_eq!(aggregate.usage.usage_partial_count, 1);
        assert_eq!(aggregate.usage.token_usage_gap_count, 1);
        assert_eq!(aggregate.usage.token_output.known_sum, 0);
        assert_eq!(aggregate.usage.token_output.known_count, 1);
        assert_eq!(aggregate.usage.known_token_lower_bound, 7);
    }

    #[tokio::test]
    async fn provider_runtime_db_query_returns_empty_when_no_records_match() {
        let database =
            crate::TestDatabase::new_sqlite_default("provider-runtime-empty-range.sqlite").await;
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

    #[tokio::test]
    async fn provider_runtime_reads_frozen_api_after_channel_switch_and_owned_delete() {
        use crate::request_record::{
            RequestRecordRepository, models_list_record_fixture, success_record_fixture,
        };
        let database =
            crate::TestDatabase::new_sqlite_default("provider-runtime-frozen.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        RequestRecordRepository::insert(
            &database,
            &success_record_fixture("9bd3c9a0-b5cb-4375-b5e8-b44eddb8bc5c", 1_000),
        )
        .await
        .unwrap();
        RequestRecordRepository::insert(
            &database,
            &models_list_record_fixture("abd3c9a0-b5cb-4375-b5e8-b44eddb8bc5c", 1_001),
        )
        .await
        .unwrap();
        let before = get_provider_runtime_aggregates_in_range(&database, 0, 10_000, Some(201))
            .await
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].provider_id, 201);
        assert_eq!(
            before[0].channel_api,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions
            }
        );
        assert_eq!(
            before[0].request_count, 1,
            "local directory never enters dispatched runtime aggregates"
        );
        assert_eq!(before[0].usage.usage_fact_count, 1);
        assert_eq!(
            before[0].usage.token_output.known_count, 0,
            "unobserved output is not a known zero"
        );
        assert_eq!(before[0].avg_time_to_first_response_body_ms, Some(20.0));
        assert_eq!(before[0].avg_total_latency_ms, Some(40.0));
        database.execute_batch(
            "BEGIN;INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at)
             VALUES(203,201,2,'new-channel',TRUE,'QUEUE','GEMINI',1,'{\"base_url_override\":null,\"use_proxy\":false}',2);
             UPDATE provider SET current_version_id=203,current_name='new-channel',revision=revision+1,deleted_at=2,updated_at=2 WHERE id=201;
             UPDATE model SET deleted_at=2,revision=revision+1,updated_at=2 WHERE id=301;
             UPDATE provider_credential SET secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL,is_enabled=FALSE,deleted_at=2,updated_at=2 WHERE id=501;COMMIT;"
        ).await.unwrap();
        let after = get_provider_runtime_aggregates_in_range(&database, 0, 10_000, Some(201))
            .await
            .unwrap();
        assert_eq!(after, before);
        assert!(
            get_provider_runtime_aggregates_in_range(&database, 0, 10_000, Some(999))
                .await
                .unwrap()
                .is_empty()
        );
    }
}
