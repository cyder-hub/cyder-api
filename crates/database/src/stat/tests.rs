use super::usage::{calculate_success_rate, start_of_day_timestamp_ms_at};
use super::{
    UsageStatsGroupBy, get_dashboard_overview_stats, get_dashboard_today_stats,
    get_dashboard_top_models, get_system_overview_stats, get_usage_stats_aggregates,
};
use crate::{
    TestDatabase,
    provider_runtime::get_provider_runtime_aggregates_in_range,
    request_record::{
        PersistOutcome, RequestRecordRepository, models_list_record_fixture, success_record_fixture,
    },
    runtime::DatabaseRuntime,
};
use chrono::TimeZone;
use cyder_domain::{
    enums::{ExecutionStage, ProxyErrorCode, ResponseVisibility, UpstreamOutcome},
    request_evidence::{
        BillingContextSnapshot, ErrorFacts, EvidenceEnvelopeV15, EvidenceEnvelopeV15Input,
        RequestRecord, TerminalOutcome, build_initial_cost_fact,
    },
    usage::{
        UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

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
        source.contains("akc.key_prefix || '***' || akc.key_last4"),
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

fn stat_usage_fact_with_tokens(input_tokens: i64, output_tokens: i64) -> UsageFact {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    for (meter, quantity) in [
        (UsageMeter::TokenUncachedInput, input_tokens),
        (UsageMeter::TokenCacheRead, 0),
        (UsageMeter::TokenOutput, output_tokens),
        (UsageMeter::ImageInputCount, 0),
        (UsageMeter::ImageOutputCount, 0),
    ] {
        observation
            .observe_meter(meter, quantity, UsageEvidenceSource::ProviderReported)
            .unwrap();
    }
    UsageFact::freeze(observation, UsageFinality::Final)
        .unwrap()
        .fact
}

fn stat_usage_fact() -> UsageFact {
    stat_usage_fact_with_tokens(10, 20)
}

fn upstream_error_record(request_id: &str, received_at: i64) -> RequestRecord {
    let mut record = success_record_fixture(request_id, received_at)
        .facts()
        .clone();
    record.upstream.as_mut().unwrap().http_status = Some(503);
    record.upstream_outcome = UpstreamOutcome::Failed;
    record.downstream_http_status = Some(503);
    record.outcome = TerminalOutcome::error(
        ExecutionStage::UpstreamResponse,
        ResponseVisibility::NotVisible,
        ErrorFacts::try_new(
            ProxyErrorCode::UpstreamServiceError,
            503,
            None,
            None,
            "Upstream service failed.",
        )
        .unwrap(),
    )
    .unwrap();
    RequestRecord::try_new(record).unwrap()
}

async fn persist_stat_record(
    database: &DatabaseRuntime,
    record: RequestRecord,
    usage_fact: Option<UsageFact>,
) {
    let billing_context = record.timing().upstream_request_sent_at.map(|sent| {
        BillingContextSnapshot::try_new(
            sent,
            cyder_domain::enums::BillingMode::Free,
            None,
            None,
            None,
        )
        .unwrap()
    });
    let initial_cost_fact =
        build_initial_cost_fact(&record, usage_fact.as_ref(), billing_context.as_ref(), None)
            .unwrap();
    let envelope = EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: record,
        usage_fact,
        billing_context,
        rating_context: None,
        initial_cost_fact,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    assert!(matches!(
        RequestRecordRepository::persist_envelope(database, &envelope)
            .await
            .unwrap(),
        PersistOutcome::Inserted { .. }
    ));
}

async fn seed_stat_records(context: &TestDatabase, now_ms: i64) {
    context.seed_terminal_evidence_identity_fixture().await;
    let database = context.runtime();
    persist_stat_record(
        &database,
        success_record_fixture("018fa7d8-6a00-4c9a-8f7e-100000000000", now_ms - 3_000),
        Some(stat_usage_fact()),
    )
    .await;
    persist_stat_record(
        &database,
        upstream_error_record("018fa7d8-6a00-4c9a-8f7e-101000000000", now_ms - 2_000),
        Some(stat_usage_fact_with_tokens(0, 0)),
    )
    .await;
    persist_stat_record(
        &database,
        models_list_record_fixture("018fa7d8-6a00-4c9a-8f7e-102000000000", now_ms - 1_000),
        None,
    )
    .await;
}

#[tokio::test]
async fn sqlite_runtime_dashboard_and_usage_queries_preserve_aggregate_results() {
    let context = TestDatabase::new_sqlite_default("stat-runtime-parity.sqlite").await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    seed_stat_records(&context, now_ms).await;
    let database = context.runtime();

    let system = get_system_overview_stats(&database)
        .await
        .expect("system overview should load");
    assert_eq!(system.providers_count, 1);
    assert_eq!(system.models_count, 1);
    assert_eq!(system.provider_credentials_count, 1);

    let overview = get_dashboard_overview_stats(&database)
        .await
        .expect("dashboard overview should load");
    assert_eq!(overview.provider_count, 1);
    assert_eq!(overview.enabled_provider_count, 1);
    assert_eq!(overview.model_count, 1);
    assert_eq!(overview.enabled_model_count, 1);
    assert_eq!(overview.provider_credential_count, 1);
    assert_eq!(overview.enabled_provider_credential_count, 1);
    assert_eq!(overview.api_key_count, 1);
    assert_eq!(overview.enabled_api_key_count, 1);

    let today = get_dashboard_today_stats(&database, None)
        .await
        .expect("dashboard today stats should load");
    assert_eq!(today.request_count, 3);
    assert_eq!(today.success_count, 2);
    assert_eq!(today.error_count, 1);
    assert_eq!(today.usage.known_token_lower_bound, 30);
    assert_eq!(today.usage.usage_fact_count, 2);
    assert_eq!(today.usage.token_usage_gap_count, 0);
    assert_eq!(today.total_latency_sample_count, 3);

    let top_models = get_dashboard_top_models(&database, 10, None)
        .await
        .expect("dashboard top models should load");
    assert_eq!(top_models.len(), 1);
    assert_eq!(top_models[0].provider_id, 201);
    assert_eq!(top_models[0].model_id, 301);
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
    assert_eq!(usage[0].provider_id, Some(201));
    assert_eq!(usage[0].request_count, 2);
    assert_eq!(usage[0].success_count, 1);
    assert_eq!(usage[0].error_count, 1);
    assert_eq!(usage[0].usage.known_token_lower_bound, 30);
    assert_eq!(usage[0].usage.usage_fact_count, 2);
}

#[tokio::test]
async fn renamed_entities_are_reaggregated_by_stable_identity() {
    let context = TestDatabase::new_sqlite_default("stat-rename-reaggregation.sqlite").await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    seed_stat_records(&context, now_ms).await;
    let database = context.runtime();
    context
        .execute_sqlite_batch(
            "BEGIN;
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, channel_type, config_structure_version, config_json, created_at
             ) VALUES (1202, 201, 2, 'Provider Current', TRUE, 'QUEUE', 'OPENAI', 1,
                '{\"base_url_override\":null,\"use_proxy\":false}', 2);
             UPDATE provider
                SET current_version_id = 1202, current_name = 'Provider Current',
                    revision = 1, updated_at = 2
              WHERE id = 201;
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES (
                1302, 301, 201, 2, 'gateway-current', 'upstream-model',
                TRUE, TRUE, 2
             );
             UPDATE model
                SET current_version_id = 1302, current_public_name = 'gateway-current',
                    revision = 1, updated_at = 2
              WHERE id = 301;
             INSERT INTO api_key_version (
                id, api_key_id, version_no, name, is_enabled, expires_at,
                default_action, rate_limit_rpm, max_concurrent_requests,
                quota_daily_requests, quota_daily_tokens, quota_monthly_tokens, created_at
             ) VALUES (
                1102, 101, 2, 'Ops current', TRUE, NULL,
                'ALLOW', NULL, NULL, NULL, NULL, NULL, 2
             );
             UPDATE api_key
                SET current_version_id = 1102, current_name = 'Ops current',
                    revision = 1, updated_at = 2
              WHERE id = 101;
             COMMIT;",
        )
        .await
        .expect("terminal entity versions should be renamed");
    persist_stat_record(
        &database,
        success_record_fixture("018fa7d8-6a00-4c9a-8f7e-103000000000", now_ms - 500),
        Some(stat_usage_fact()),
    )
    .await;

    let top_models = get_dashboard_top_models(&database, 1, None)
        .await
        .expect("renamed top models should load");
    assert_eq!(top_models.len(), 1);
    assert_eq!(top_models[0].provider_id, 201);
    assert_eq!(top_models[0].provider_key, "provider-key");
    assert_eq!(top_models[0].model_id, 301);
    assert_eq!(top_models[0].public_name, "gateway-current");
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
    assert_eq!(provider_usage[0].group_id, 201);
    assert_eq!(provider_usage[0].group_label, "provider-key");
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
    assert_eq!(model_usage[0].group_id, 301);
    assert_eq!(model_usage[0].group_label, "provider-key/gateway-current");
    assert_eq!(model_usage[0].request_count, 3);
    assert_eq!(model_usage[0].success_count, 2);
    assert_eq!(model_usage[0].error_count, 1);
    assert_eq!(
        model_usage[0].avg_time_to_first_response_body_ms,
        Some(20.0)
    );
    assert_eq!(model_usage[0].time_to_first_response_body_sample_count, 3);
    assert_eq!(model_usage[0].avg_ttft_ms, None);
    assert_eq!(model_usage[0].ttft_sample_count, 0);
    assert_eq!(model_usage[0].avg_total_latency_ms, Some(40.0));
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
    assert_eq!(api_key_usage[0].group_id, 101);
    assert_eq!(api_key_usage[0].group_label, "Ops current");
    assert_eq!(
        api_key_usage[0].group_detail.as_deref(),
        Some("cyde***last")
    );
    assert_eq!(api_key_usage[0].request_count, 4);
    assert_eq!(api_key_usage[0].success_count, 3);
    assert_eq!(api_key_usage[0].error_count, 1);
    assert_eq!(api_key_usage[0].avg_total_latency_ms, Some(40.0));
    assert_eq!(api_key_usage[0].total_latency_sample_count, 3);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_request_record_fallback_queries_preserve_snapshot_and_timing_semantics() {
    const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const POSTGRES_SMOKE_DATABASE: &str = "cyder_schema_test";
    let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_SMOKE_DATABASE,
        "postgres",
    );
    let context = TestDatabase::new_postgres(&database_url).await;
    context.seed_terminal_evidence_identity_fixture().await;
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
