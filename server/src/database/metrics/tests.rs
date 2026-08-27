use super::*;
use crate::database::TestDatabase;
use crate::domain::usage::{
    UsageEvidenceSource, UsageFinality, UsageObservation, UsageProducerProfile,
};

#[test]
fn partial_usage_aggregate_preserves_known_zero_and_gap_evidence() {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    observation
        .observe_meter(
            UsageMeter::TokenUncachedInput,
            7,
            UsageEvidenceSource::ProviderReported,
        )
        .expect("known input should be valid");
    observation
        .observe_meter(
            UsageMeter::TokenOutput,
            0,
            UsageEvidenceSource::ProviderReported,
        )
        .expect("known zero output should be valid");
    let fact = UsageFact::freeze(observation, UsageFinality::NonFinal)
        .expect("partial usage should freeze")
        .fact;

    let aggregate =
        MetricUsageAggregate::from_usage_fact(Some(&fact)).expect("partial usage should aggregate");
    assert_eq!(aggregate.token_uncached_input.known_sum, 7);
    assert_eq!(aggregate.token_uncached_input.known_count, 1);
    assert_eq!(aggregate.token_output.known_sum, 0);
    assert_eq!(aggregate.token_output.known_count, 1);
    assert_eq!(aggregate.token_cache_read.known_count, 0);
    assert_eq!(aggregate.usage_fact_count, 1);
    assert_eq!(aggregate.usage_partial_count, 1);
    assert_eq!(aggregate.usage_non_final_count, 1);
    assert_eq!(aggregate.token_usage_gap_count, 1);
    assert_eq!(aggregate.known_input_token_lower_bound, 7);
    assert_eq!(aggregate.known_token_lower_bound, 7);

    assert_eq!(
        MetricUsageAggregate::from_usage_fact(None).expect("missing usage should aggregate"),
        MetricUsageAggregate::default(),
    );
}

async fn insert_marker_parents(database: &TestDatabase, ids: &[i64]) {
    for id in ids {
        let request_id = format!("00000000-0000-4000-8000-{id:012x}");
        database
            .execute_batch(format!(
                "INSERT INTO request_record (
                        record_id, request_id,
                        api_key_id, api_key_name, api_key_prefix, api_key_last4,
                        operation, downstream_protocol, stream_mode, downstream_method,
                        upstream_outcome, actual_response_mode, downstream_http_status,
                        status, terminal_stage, visibility,
                        received_at, completed_at, total_duration_ms
                     ) VALUES (
                        {id}, '{request_id}',
                        1, 'metrics key', 'cyde', 'last',
                        'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                        'NOT_DISPATCHED', 'NON_STREAMING', 200,
                        'SUCCESS', 'downstream_send', 'headers_committed',
                        1000, 1001, 1
                     );"
            ))
            .await
            .expect("metric marker parent RequestRecord should insert");
    }
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_metric_rollup_queries_match_sqlite_contract() {
    const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const POSTGRES_SMOKE_DATABASE: &str = "cyder_r1_migration_smoke";
    let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_SMOKE_DATABASE,
        "postgres",
    );
    let context = TestDatabase::new_postgres(&database_url).await;
    let database = context.runtime();
    insert_marker_parents(&context, &[1, 2]).await;

    let first = request_delta(60_000, "provider", "7");
    let mut second = request_delta(120_000, "provider", "7");
    second.success_count = 0;
    second.cancelled_count = 1;
    second.updated_at = 2;
    for (request_record_id, delta, status) in [(1, first, 500), (2, second, 429)] {
        ingest_metric_rollups(
            &database,
            &MetricIngestedRequestRecord {
                request_record_id,
                received_at: delta.bucket_start_ms,
                completed_at: delta.bucket_start_ms + 250,
                ingested_at: 180_000,
            },
            &[delta],
            &[MetricHttpStatusRollupMinute {
                bucket_start_ms: request_record_id * 60_000,
                scope_type: "provider".to_string(),
                scope_id: "7".to_string(),
                http_status: status,
                count: request_record_id,
                created_at: 1,
                updated_at: 1,
            }],
        )
        .await
        .expect("PostgreSQL rollup ingestion should succeed");
    }

    let aggregate =
        query_request_window_aggregates(&database, 0, 180_000, Some("provider"), Some("7"))
            .await
            .expect("PostgreSQL window aggregate should load")
            .into_iter()
            .next()
            .expect("provider aggregate should exist");
    assert_eq!(aggregate.request_count, 2);
    assert_eq!(aggregate.success_count, 1);
    assert_eq!(aggregate.cancelled_count, 1);
    assert_eq!(aggregate.time_to_first_response_body_sum_ms, 200);
    assert_eq!(aggregate.ttft_sum_ms, 160);
    assert_eq!(aggregate.total_latency_sum_ms, 500);
    assert_eq!(aggregate.token_uncached_input_sum, 20);
    assert_eq!(aggregate.token_output_sum, 40);
    assert_eq!(aggregate.usage_fact_count, 2);

    assert_eq!(
        query_http_status_breakdown(&database, 0, 180_000, "provider", "7")
            .await
            .expect("PostgreSQL status aggregate should load"),
        vec![
            MetricHttpStatusCount {
                status_code: 429,
                count: 2,
            },
            MetricHttpStatusCount {
                status_code: 500,
                count: 1,
            },
        ],
    );
}

fn request_delta(
    bucket_start_ms: i64,
    scope_type: &str,
    scope_id: &str,
) -> MetricRequestRollupMinute {
    MetricRequestRollupMinute {
        bucket_start_ms,
        scope_type: scope_type.to_string(),
        scope_id: scope_id.to_string(),
        scope_label: (scope_type != "global").then(|| format!("{scope_type}:{scope_id}")),
        request_count: 1,
        success_count: 1,
        error_count: 0,
        cancelled_count: 0,
        time_to_first_response_body_sum_ms: 100,
        time_to_first_response_body_count: 1,
        ttft_sum_ms: 80,
        ttft_count: 1,
        total_latency_sum_ms: 250,
        total_latency_count: 1,
        token_uncached_input_sum: 10,
        token_uncached_input_known_count: 1,
        token_cache_write_sum: 0,
        token_cache_write_known_count: 1,
        token_cache_read_sum: 0,
        token_cache_read_known_count: 1,
        token_output_sum: 20,
        token_output_known_count: 1,
        request_meter_sum: 1,
        request_meter_known_count: 1,
        image_input_count_sum: 0,
        image_input_count_known_count: 1,
        image_output_count_sum: 0,
        image_output_count_known_count: 0,
        reasoning_output_tokens_sum: 3,
        reasoning_output_tokens_known_count: 1,
        image_input_tokens_sum: 0,
        image_input_tokens_known_count: 0,
        image_output_tokens_sum: 0,
        image_output_tokens_known_count: 0,
        usage_fact_count: 1,
        usage_complete_count: 1,
        usage_partial_count: 0,
        usage_non_final_count: 0,
        token_usage_gap_count: 0,
        created_at: 1,
        updated_at: 1,
    }
}

#[tokio::test]
async fn ingest_marker_is_idempotent() {
    let context = TestDatabase::new_sqlite_default("metrics-marker.sqlite").await;
    let database = context.runtime();
    insert_marker_parents(&context, &[42]).await;
    let marker = MetricIngestedRequestRecord {
        request_record_id: 42,
        received_at: 1_000,
        completed_at: 1_500,
        ingested_at: 2_000,
    };

    assert!(
        ingest_metric_rollups(&database, &marker, &[], &[])
            .await
            .unwrap()
    );
    assert!(
        !ingest_metric_rollups(&database, &marker, &[], &[])
            .await
            .unwrap()
    );
    assert_eq!(
        count_ingested_request_record_markers(&database)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn request_rollup_deltas_accumulate_by_scope() {
    let context = TestDatabase::new_sqlite_default("metrics-rollup.sqlite").await;
    let database = context.runtime();
    insert_marker_parents(&context, &[1, 2]).await;
    let mut second = request_delta(60_000, "provider", "7");
    second.success_count = 0;
    second.error_count = 0;
    second.cancelled_count = 1;
    second.updated_at = 2;

    let first = request_delta(60_000, "provider", "7");
    for (request_record_id, delta) in [(1, first), (2, second)] {
        assert!(
            ingest_metric_rollups(
                &database,
                &MetricIngestedRequestRecord {
                    request_record_id,
                    received_at: 60_000,
                    completed_at: 60_250,
                    ingested_at: 120_000,
                },
                &[delta],
                &[],
            )
            .await
            .unwrap()
        );
    }

    let aggregates =
        query_request_window_aggregates(&database, 0, 120_000, Some("provider"), Some("7"))
            .await
            .unwrap();
    assert_eq!(aggregates.len(), 1);
    assert_eq!(aggregates[0].request_count, 2);
    assert_eq!(aggregates[0].success_count, 1);
    assert_eq!(aggregates[0].error_count, 0);
    assert_eq!(aggregates[0].cancelled_count, 1);
    assert_eq!(aggregates[0].time_to_first_response_body_sum_ms, 200);
    assert_eq!(aggregates[0].ttft_sum_ms, 160);
    assert_eq!(aggregates[0].ttft_count, 2);
    assert_eq!(aggregates[0].total_latency_count, 2);
    assert_eq!(aggregates[0].token_uncached_input_sum, 20);
    assert_eq!(aggregates[0].token_output_sum, 40);
    assert_eq!(aggregates[0].usage_fact_count, 2);
}

#[tokio::test]
async fn request_rollup_window_preserves_independent_latency_sample_counts() {
    let context = TestDatabase::new_sqlite_default("metrics-weighted-window.sqlite").await;
    let database = context.runtime();
    insert_marker_parents(&context, &[1, 2]).await;
    let first = request_delta(60_000, "global", "global");
    let mut second = request_delta(120_000, "global", "global");
    second.time_to_first_response_body_sum_ms = 300;
    second.time_to_first_response_body_count = 3;
    second.ttft_sum_ms = 600;
    second.ttft_count = 3;
    second.total_latency_sum_ms = 900;
    second.total_latency_count = 3;

    for (request_record_id, delta) in [(1, first), (2, second)] {
        ingest_metric_rollups(
            &database,
            &MetricIngestedRequestRecord {
                request_record_id,
                received_at: delta.bucket_start_ms,
                completed_at: delta.bucket_start_ms + 1,
                ingested_at: 180_000,
            },
            &[delta],
            &[],
        )
        .await
        .unwrap();
    }

    let aggregate = query_request_window_aggregates(&database, 0, 180_000, Some("global"), None)
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("global aggregate");
    assert_eq!(aggregate.time_to_first_response_body_sum_ms, 400);
    assert_eq!(aggregate.time_to_first_response_body_count, 4);
    assert_eq!(aggregate.ttft_sum_ms, 680);
    assert_eq!(aggregate.ttft_count, 4);
    assert_eq!(aggregate.total_latency_sum_ms, 1_150);
    assert_eq!(aggregate.total_latency_count, 4);
    assert_eq!(
        aggregate.time_to_first_response_body_sum_ms as f64
            / aggregate.time_to_first_response_body_count as f64,
        100.0
    );
    assert_eq!(
        aggregate.ttft_sum_ms as f64 / aggregate.ttft_count as f64,
        170.0
    );
    assert_eq!(
        aggregate.total_latency_sum_ms as f64 / aggregate.total_latency_count as f64,
        287.5
    );
}

#[tokio::test]
async fn http_status_queries_aggregate_and_sort() {
    let context = TestDatabase::new_sqlite_default("metrics-http-status.sqlite").await;
    let database = context.runtime();
    insert_marker_parents(&context, &[1]).await;
    let http_status_rollups = [
        MetricHttpStatusRollupMinute {
            bucket_start_ms: 60_000,
            scope_type: "provider".to_string(),
            scope_id: "7".to_string(),
            http_status: 500,
            count: 1,
            created_at: 1,
            updated_at: 1,
        },
        MetricHttpStatusRollupMinute {
            bucket_start_ms: 120_000,
            scope_type: "provider".to_string(),
            scope_id: "7".to_string(),
            http_status: 429,
            count: 3,
            created_at: 1,
            updated_at: 1,
        },
        MetricHttpStatusRollupMinute {
            bucket_start_ms: 120_000,
            scope_type: "provider".to_string(),
            scope_id: "7".to_string(),
            http_status: 500,
            count: 2,
            created_at: 1,
            updated_at: 1,
        },
    ];
    ingest_metric_rollups(
        &database,
        &MetricIngestedRequestRecord {
            request_record_id: 1,
            received_at: 60_000,
            completed_at: 60_250,
            ingested_at: 180_000,
        },
        &[],
        &http_status_rollups,
    )
    .await
    .unwrap();

    let statuses = query_http_status_breakdown(&database, 0, 180_000, "provider", "7")
        .await
        .unwrap();
    assert_eq!(
        statuses,
        vec![
            MetricHttpStatusCount {
                status_code: 429,
                count: 3,
            },
            MetricHttpStatusCount {
                status_code: 500,
                count: 3,
            },
        ]
    );
}
