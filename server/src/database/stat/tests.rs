use super::usage::{calculate_success_rate, start_of_day_timestamp_ms_at};
use super::{
    UsageStatsGroupBy, get_dashboard_overview_stats, get_dashboard_today_stats,
    get_dashboard_top_models, get_system_overview_stats, get_usage_stats_aggregates,
};
use crate::database::{
    TestDatabase,
    provider_runtime::get_provider_runtime_aggregates_in_range,
    request_record::{RequestRecordRepository, success_record_fixture},
};
use chrono::TimeZone;

#[test]
fn calculate_success_rate_handles_empty_and_non_empty_windows() {
    assert_eq!(calculate_success_rate(0, 0), None);
    assert_eq!(calculate_success_rate(10, 7), Some(0.7));
}

#[test]
fn start_of_today_respects_supplied_timezone() {
    let now = chrono::Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();

    let utc_start = start_of_day_timestamp_ms_at(now, None).expect("utc boundary should calculate");
    let shanghai_start = start_of_day_timestamp_ms_at(now, Some("Asia/Shanghai"))
        .expect("shanghai boundary should calculate");

    assert_ne!(utc_start, shanghai_start);
    assert_eq!(utc_start - shanghai_start, 8 * 60 * 60 * 1000);
    assert!(start_of_day_timestamp_ms_at(now, Some("Not/AZone")).is_err());
}

#[test]
fn dashboard_stat_queries_keep_database_side_aggregation_guards() {
    let source = [
        include_str!("mod.rs"),
        include_str!("overview.rs"),
        include_str!("usage.rs"),
    ]
    .join("\n");
    let legacy_api_key_type = ["Full", "System", "Api", "Key"].join("");
    let legacy_api_key_name = ["system", "_api_key"].concat();
    let legacy_api_key_join = [
        "LEFT JOIN",
        legacy_api_key_name.as_str(),
        "sak ON sak.id = rl.api_key_id",
    ]
    .join(" ");

    assert!(
        !source.contains(&legacy_api_key_type) && !source.contains(&legacy_api_key_join),
        "dashboard and usage stats should not depend on legacy {legacy_api_key_name} queries",
    );
    assert!(
        source.contains("ak.key_prefix || '***' || ak.key_last4"),
        "api key grouping should expose masked key detail instead of the raw secret",
    );
    assert!(
        source.contains("CAST(COUNT(*) AS BIGINT) AS request_count")
            && source.contains(
                "CAST(COUNT(DISTINCT CASE WHEN rr.upstream_request_sent_after_ms IS NOT NULL THEN rr.provider_id ELSE NULL END) AS BIGINT) AS active_provider_count",
            )
            && source.contains(
                "CAST(COALESCE(SUM({alias}.token_uncached_input_quantity), 0) AS BIGINT)",
            )
            && source.contains("usage_fact_count")
            && source.contains("token_usage_gap_count"),
        "today summary should remain a database-side aggregate query",
    );
}

const STAT_SEED_SQL: &str = "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, description,
                default_action, is_enabled, expires_at, rate_limit_rpm, max_concurrent_requests,
                quota_daily_requests, quota_daily_tokens, quota_monthly_tokens,
                deleted_at, created_at, updated_at
            ) VALUES (
                1, 'hash', 'ck-test', 'test', 'Ops key', NULL,
                'ALLOW', 1, NULL, NULL, NULL,
                NULL, NULL, NULL,
                NULL, 1, 1
            );

            INSERT INTO provider (
                id, provider_key, name, is_enabled, deleted_at,
                created_at, updated_at, provider_api_key_mode
            ) VALUES (
                10, 'openai-main', 'OpenAI Main', 1, NULL,
                1, 1, 'QUEUE'
            );

            INSERT INTO upstream_source (
                id, provider_id, profile_type, base_url, use_proxy,
                chat_completions_enabled, embeddings_enabled, rerank_enabled,
                is_enabled, is_default, deleted_at, created_at, updated_at
            ) VALUES (
                15, 10, 'OPENAI', 'https://api.example.com/v1', 0,
                1, 1, 0,
                1, 1, NULL, 1, 1
            );

            INSERT INTO provider_api_key (
                id, provider_id, description, key_prefix, key_last4,
                secret_ciphertext, secret_nonce, secret_format_version,
                secret_key_fingerprint, secret_hmac,
                deleted_at, is_enabled, created_at, updated_at
            ) VALUES (
                20, 10, NULL, 'sk-prov', 'ider',
                X'00', X'000000000000000000000000000000000000000000000000', 1,
                '0000000000000000000000000000000000000000000000000000000000000000',
                '1111111111111111111111111111111111111111111111111111111111111111',
                NULL, 1, 1, 1
            );

            INSERT INTO model (
                id, provider_id, model_name, real_model_name,
                model_kind, source_selection_mode,
                is_enabled, deleted_at, created_at, updated_at
            ) VALUES (
                30, 10, 'gpt-test', 'gpt-test-real',
                'CHAT', 'INHERIT_ALL', 1, NULL, 1, 1
            );

            INSERT INTO request_record (
                record_id, request_id, client_request_id,
                api_key_id, api_key_name, api_key_prefix, api_key_last4,
                operation, downstream_protocol, stream_mode, downstream_method,
                requested_model_name, base_requested_model_name,
                provider_id, provider_key, provider_name,
                model_id, model_name, real_model_name, model_kind,
                source_id, source_profile_type, upstream_protocol, source_selection_reason,
                provider_key_id, provider_key_prefix, provider_key_last4,
                upstream_method, upstream_http_status, upstream_outcome,
                actual_response_mode, downstream_http_status,
                status, terminal_stage, visibility,
                error_code, error_http_status, error_summary,
                error_summary_truncated, error_summary_original_bytes,
                received_at, completed_at, total_duration_ms,
                upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                first_token_after_ms, max_upstream_response_idle_ms
            ) VALUES
            (
                100, '018fa7d8-6a00-4c9a-8f7e-100000000000', 'stat-client',
                1, 'Ops key', 'ck-test', 'test',
                'GENERATION', 'OPENAI', 'STREAMING', 'POST',
                'gpt-test', 'gpt-test',
                10, 'openai-main', 'OpenAI Main',
                30, 'gpt-test', 'gpt-test-real', 'CHAT',
                15, 'OPENAI', 'OPENAI', 'protocol_match',
                20, 'sk-prov', 'ider',
                'POST', 200, 'SUCCEEDED',
                'STREAMING', 200,
                'SUCCESS', 'downstream_send', 'headers_committed',
                NULL, NULL, NULL, NULL, NULL,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 3000,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 2500,
                500,
                100, 150, 200, 200, 250, 50
            ),
            (
                101, '018fa7d8-6a00-4c9a-8f7e-101000000000', 'stat-client',
                1, 'Ops key', 'ck-test', 'test',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'gpt-test', 'gpt-test',
                10, 'openai-main', 'OpenAI Main',
                30, 'gpt-test', 'gpt-test-real', 'CHAT',
                15, 'OPENAI', 'OPENAI', 'protocol_match',
                20, 'sk-prov', 'ider',
                'POST', 503, 'FAILED',
                'NON_STREAMING', 503,
                'ERROR', 'upstream_response', 'not_visible',
                'upstream_service_error', 503, 'Upstream service failed.', 0, 24,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 2000,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 1450,
                550,
                250, 275, 300, NULL, NULL, 25
            ),
            (
                102, '018fa7d8-6a00-4c9a-8f7e-102000000000', NULL,
                1, 'Ops key', 'ck-test', 'test',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                NULL, NULL,
                NULL, NULL, NULL,
                NULL, NULL, NULL, NULL,
                NULL, NULL, NULL, NULL,
                NULL, NULL, NULL,
                NULL, NULL, 'NOT_DISPATCHED',
                'NON_STREAMING', 200,
                'SUCCESS', 'downstream_send', 'headers_committed',
                NULL, NULL, NULL, NULL, NULL,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 1000,
                CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 900,
                100,
                NULL, NULL, NULL, NULL, NULL, NULL
            );

            INSERT INTO usage_fact (
                request_record_id, schema_version, billability, completeness, finality,
                token_uncached_input_quantity, token_uncached_input_source,
                token_cache_write_quantity, token_cache_write_source,
                token_cache_read_quantity, token_cache_read_source,
                token_output_quantity, token_output_source,
                request_count_quantity, request_count_source,
                image_input_count_quantity, image_input_count_source,
                image_output_count_quantity, image_output_count_source,
                reasoning_output_tokens_quantity, reasoning_output_tokens_source,
                image_input_tokens_quantity, image_input_tokens_source,
                image_output_tokens_quantity, image_output_tokens_source
            ) VALUES (
                100, 1, 1, 1, 1,
                10, 2,
                NULL, NULL,
                0, 2,
                20, 1,
                1, 2,
                0, 2,
                0, 2,
                5, 1,
                NULL, NULL,
                NULL, NULL
            );";

#[tokio::test]
async fn sqlite_runtime_dashboard_and_usage_queries_preserve_aggregate_results() {
    let context = TestDatabase::new_sqlite_default("stat-runtime-parity.sqlite").await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    context
        .execute_sqlite_batch(STAT_SEED_SQL)
        .await
        .expect("stat seed rows should insert");
    let database = context.runtime();

    let system = get_system_overview_stats(&database)
        .await
        .expect("system overview should load");
    assert_eq!(system.providers_count, 1);
    assert_eq!(system.models_count, 1);
    assert_eq!(system.provider_keys_count, 1);

    let overview = get_dashboard_overview_stats(&database)
        .await
        .expect("dashboard overview should load");
    assert_eq!(overview.provider_count, 1);
    assert_eq!(overview.enabled_provider_count, 1);
    assert_eq!(overview.model_count, 1);
    assert_eq!(overview.enabled_model_count, 1);
    assert_eq!(overview.provider_key_count, 1);
    assert_eq!(overview.enabled_provider_key_count, 1);
    assert_eq!(overview.api_key_count, 1);
    assert_eq!(overview.enabled_api_key_count, 1);

    let today = get_dashboard_today_stats(&database, None)
        .await
        .expect("dashboard today stats should load");
    assert_eq!(today.request_count, 3);
    assert_eq!(today.success_count, 2);
    assert_eq!(today.error_count, 1);
    assert_eq!(today.usage.known_token_lower_bound, 30);
    assert_eq!(today.usage.usage_fact_count, 1);
    assert_eq!(today.usage.token_usage_gap_count, 0);
    assert_eq!(today.total_latency_sample_count, 3);

    let top_models = get_dashboard_top_models(&database, 10, None)
        .await
        .expect("dashboard top models should load");
    assert_eq!(top_models.len(), 1);
    assert_eq!(top_models[0].provider_id, 10);
    assert_eq!(top_models[0].model_id, 30);
    assert_eq!(top_models[0].request_count, 2);
    assert_eq!(top_models[0].usage.known_token_lower_bound, 30);
    assert_eq!(top_models[0].usage.token_usage_gap_count, 0);

    let usage = get_usage_stats_aggregates(
        &database,
        now_ms - 60_000,
        now_ms + 1_000,
        "day",
        UsageStatsGroupBy::Provider,
        None,
        None,
        None,
        None,
    )
    .await
    .expect("usage stats should load");
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].provider_id, Some(10));
    assert_eq!(usage[0].request_count, 2);
    assert_eq!(usage[0].success_count, 1);
    assert_eq!(usage[0].error_count, 1);
    assert_eq!(usage[0].usage.known_token_lower_bound, 30);
    assert_eq!(usage[0].usage.usage_fact_count, 1);
}

#[tokio::test]
async fn renamed_entities_are_reaggregated_by_stable_identity() {
    let context = TestDatabase::new_sqlite_default("stat-rename-reaggregation.sqlite").await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    context
        .execute_sqlite_batch(STAT_SEED_SQL)
        .await
        .expect("stat seed rows should insert");
    context
        .execute_sqlite_batch(
            "UPDATE provider
                    SET provider_key = 'openai-current', name = 'OpenAI Current'
                  WHERE id = 10;
                 UPDATE model
                    SET model_name = 'gpt-current', real_model_name = 'gpt-current-real'
                  WHERE id = 30;
                 UPDATE api_key
                    SET name = 'Ops current', key_prefix = 'ck-current', key_last4 = 'rent'
                  WHERE id = 1;
                 INSERT INTO request_record (
                    record_id, request_id, client_request_id,
                    api_key_id, api_key_name, api_key_prefix, api_key_last4,
                    operation, downstream_protocol, stream_mode, downstream_method,
                    requested_model_name, base_requested_model_name,
                    provider_id, provider_key, provider_name,
                    model_id, model_name, real_model_name, model_kind,
                    source_id, source_profile_type, upstream_protocol, source_selection_reason,
                    provider_key_id, provider_key_prefix, provider_key_last4,
                    upstream_method, upstream_http_status, upstream_outcome,
                    actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility,
                    error_code, error_http_status, error_summary,
                    error_summary_truncated, error_summary_original_bytes,
                    received_at, completed_at, total_duration_ms,
                    upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                    upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                    first_token_after_ms, max_upstream_response_idle_ms
                 )
                 SELECT
                    103, '018fa7d8-6a00-4c9a-8f7e-103000000000', client_request_id,
                    api_key_id, 'Ops current', 'ck-current', 'rent',
                    operation, downstream_protocol, stream_mode, downstream_method,
                    'gpt-current', 'gpt-current',
                    provider_id, 'openai-current', 'OpenAI Current',
                    model_id, 'gpt-current', 'gpt-current-real', model_kind,
                    source_id, source_profile_type, upstream_protocol, source_selection_reason,
                    provider_key_id, provider_key_prefix, provider_key_last4,
                    upstream_method, upstream_http_status, upstream_outcome,
                    actual_response_mode, downstream_http_status,
                    status, terminal_stage, visibility,
                    error_code, error_http_status, error_summary,
                    error_summary_truncated, error_summary_original_bytes,
                    received_at + 1, received_at + 601, 600,
                    upstream_request_sent_after_ms, upstream_response_headers_after_ms,
                    upstream_first_body_chunk_after_ms, first_response_body_after_ms,
                    first_token_after_ms, max_upstream_response_idle_ms
                   FROM request_record
                  WHERE record_id = 100;
                 INSERT INTO usage_fact
                 SELECT 103, schema_version, billability, completeness, finality,
                        token_uncached_input_quantity, token_uncached_input_source,
                        token_cache_write_quantity, token_cache_write_source,
                        token_cache_read_quantity, token_cache_read_source,
                        token_output_quantity, token_output_source,
                        request_count_quantity, request_count_source,
                        image_input_count_quantity, image_input_count_source,
                        image_output_count_quantity, image_output_count_source,
                        reasoning_output_tokens_quantity, reasoning_output_tokens_source,
                        image_input_tokens_quantity, image_input_tokens_source,
                        image_output_tokens_quantity, image_output_tokens_source
                   FROM usage_fact
                  WHERE request_record_id = 100;",
        )
        .await
        .expect("current entities and one historical snapshot should be renamed");
    let database = context.runtime();

    let top_models = get_dashboard_top_models(&database, 1, None)
        .await
        .expect("renamed top models should load");
    assert_eq!(top_models.len(), 1);
    assert_eq!(top_models[0].provider_id, 10);
    assert_eq!(top_models[0].provider_key, "openai-current");
    assert_eq!(top_models[0].model_id, 30);
    assert_eq!(top_models[0].model_name, "gpt-current");
    assert_eq!(top_models[0].request_count, 3);
    assert_eq!(top_models[0].usage.known_token_lower_bound, 60);

    let provider_usage = get_usage_stats_aggregates(
        &database,
        now_ms - 60_000,
        now_ms + 1_000,
        "day",
        UsageStatsGroupBy::Provider,
        None,
        None,
        None,
        None,
    )
    .await
    .expect("renamed provider usage should load");
    assert_eq!(provider_usage.len(), 1);
    assert_eq!(provider_usage[0].group_id, 10);
    assert_eq!(provider_usage[0].group_label, "openai-current");
    assert_eq!(provider_usage[0].request_count, 3);
    assert_eq!(provider_usage[0].usage.known_token_lower_bound, 60);

    let model_usage = get_usage_stats_aggregates(
        &database,
        now_ms - 60_000,
        now_ms + 1_000,
        "day",
        UsageStatsGroupBy::Model,
        None,
        None,
        None,
        None,
    )
    .await
    .expect("renamed model usage should load");
    assert_eq!(model_usage.len(), 1);
    assert_eq!(model_usage[0].group_id, 30);
    assert_eq!(model_usage[0].group_label, "openai-current/gpt-current");
    assert_eq!(model_usage[0].request_count, 3);
    assert_eq!(model_usage[0].success_count, 2);
    assert_eq!(model_usage[0].error_count, 1);
    assert_eq!(
        model_usage[0].avg_time_to_first_response_body_ms,
        Some(100.0)
    );
    assert_eq!(model_usage[0].time_to_first_response_body_sample_count, 2);
    assert_eq!(model_usage[0].avg_ttft_ms, Some(150.0));
    assert_eq!(model_usage[0].ttft_sample_count, 2);
    assert_eq!(model_usage[0].avg_total_latency_ms, Some(400.0));
    assert_eq!(model_usage[0].total_latency_sample_count, 3);

    let api_key_usage = get_usage_stats_aggregates(
        &database,
        now_ms - 60_000,
        now_ms + 1_000,
        "day",
        UsageStatsGroupBy::ApiKey,
        None,
        None,
        None,
        None,
    )
    .await
    .expect("renamed API key usage should load");
    assert_eq!(api_key_usage.len(), 1);
    assert_eq!(api_key_usage[0].group_id, 1);
    assert_eq!(api_key_usage[0].group_label, "Ops current");
    assert_eq!(
        api_key_usage[0].group_detail.as_deref(),
        Some("ck-current***rent")
    );
    assert_eq!(api_key_usage[0].request_count, 4);
    assert_eq!(api_key_usage[0].success_count, 3);
    assert_eq!(api_key_usage[0].error_count, 1);
    assert_eq!(api_key_usage[0].avg_total_latency_ms, Some(400.0));
    assert_eq!(api_key_usage[0].total_latency_sample_count, 3);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_request_record_fallback_queries_preserve_snapshot_and_timing_semantics() {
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
    let now_ms = chrono::Utc::now().timestamp_millis();
    for (request_id, received_at) in [
        ("d01cc9e5-12f7-45eb-a020-71a0b742f001", now_ms - 2),
        ("d01cc9e5-12f7-45eb-a020-71a0b742f002", now_ms - 1),
    ] {
        RequestRecordRepository::insert(
            &database,
            &success_record_fixture(request_id, received_at),
        )
        .await
        .expect("PostgreSQL RequestRecord should insert");
    }

    let today = get_dashboard_today_stats(&database, None)
        .await
        .expect("PostgreSQL dashboard fallback should load");
    assert_eq!(today.request_count, 2);
    assert_eq!(today.success_count, 2);
    assert_eq!(today.avg_total_latency_ms, Some(50.0));
    assert_eq!(today.active_provider_count, 1);

    let top_models = get_dashboard_top_models(&database, 10, None)
        .await
        .expect("PostgreSQL top model fallback should load snapshots");
    assert_eq!(top_models.len(), 1);
    assert_eq!(top_models[0].provider_id, 201);
    assert_eq!(top_models[0].model_id, 301);
    assert_eq!(top_models[0].request_count, 2);

    let usage = get_usage_stats_aggregates(
        &database,
        now_ms - 1_000,
        now_ms + 1_000,
        "day",
        UsageStatsGroupBy::Provider,
        None,
        None,
        None,
        None,
    )
    .await
    .expect("PostgreSQL usage fallback should load");
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].provider_id, Some(201));
    assert_eq!(usage[0].request_count, 2);
    assert_eq!(usage[0].avg_total_latency_ms, Some(40.0));

    let runtime =
        get_provider_runtime_aggregates_in_range(&database, now_ms - 1_000, now_ms + 1_000, None)
            .await
            .expect("PostgreSQL Provider Runtime fallback should load");
    assert_eq!(runtime.len(), 1);
    assert_eq!(runtime[0].request_count, 2);
    assert_eq!(runtime[0].avg_time_to_first_response_body_ms, Some(20.0));
    assert_eq!(runtime[0].avg_total_latency_ms, Some(40.0));
    assert_eq!(runtime[0].status_code_breakdown[0].status_code, 200);
    assert_eq!(runtime[0].status_code_breakdown[0].count, 2);
}
