use super::*;
use crate::{TestDatabase, runtime::DatabaseBackendKind};
use cyder_domain::{
    cost::{
        UsdCaptureSource, UsdCostCoverage, UsdCostFact, UsdFxSnapshot, UsdSourceCost, UsdValuation,
        rate_card::CurrencyCode, rating::RatingFingerprint,
    },
    enums::FxRateDerivation,
    fx::{FxRateProvider, FxRatio},
};

fn currency(value: &str) -> CurrencyCode {
    CurrencyCode::parse(value).unwrap()
}

fn fact(created_at: i64) -> UsdCostFact {
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Complete,
        Some(currency("CNY")),
        Some(7),
        1_000,
        RatingFingerprint::from_bytes([7; 32]),
        [9; 32],
    )
    .unwrap();
    let fx = UsdFxSnapshot::try_new(
        currency("CNY"),
        FxRatio::try_new(1, 7).unwrap(),
        20,
        21,
        FxRateDerivation::Direct,
        Some(FxRateProvider::Ecb),
        Some(90),
        100,
        99,
        1_000,
    )
    .unwrap();
    let valuation = UsdValuation::from_source(&source, Some(fx)).unwrap();
    UsdCostFact::try_new(
        42,
        source,
        valuation,
        UsdCaptureSource::Realtime,
        created_at,
    )
    .unwrap()
}

#[test]
fn fact_row_round_trips_the_frozen_source_and_fx_snapshot() {
    let expected = fact(2_000);
    let row = encode_fact_row(&expected).unwrap();
    assert_eq!(row.schema_version, 1);
    assert_eq!(row.source_coverage, "COMPLETE");
    assert_eq!(row.fx_rate_fact_id, Some(20));
    assert_eq!(decode_fact_row(row).unwrap().fact, expected);
}

#[test]
fn repeated_business_content_is_idempotent_even_when_created_at_differs() {
    let first = fact(2_000);
    let replay = fact(3_000);
    assert!(same_business_content(&first, &replay));
    assert_ne!(first.created_at(), replay.created_at());
}

#[test]
fn backfill_status_serializes_with_the_public_wire_names() {
    for status in [
        CostUsdBackfillStatus::Running,
        CostUsdBackfillStatus::Completed,
        CostUsdBackfillStatus::Interrupted,
        CostUsdBackfillStatus::Failed,
    ] {
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            format!("\"{}\"", status.as_str())
        );
    }
}

#[test]
fn invalid_persisted_source_width_is_rejected() {
    let mut row = encode_fact_row(&fact(2_000)).unwrap();
    row.source_input_fingerprint = vec![1; 31];
    assert!(matches!(
        decode_fact_row(row),
        Err(CostUsdRepositoryError::Integrity(_))
    ));
}

fn fixture_binary(database: &TestDatabase, byte: u8) -> String {
    let hex = format!("{byte:02x}").repeat(32);
    match database.runtime().backend() {
        DatabaseBackendKind::Postgres => format!("decode('{hex}', 'hex')"),
        DatabaseBackendKind::Sqlite => format!("X'{hex}'"),
    }
}

async fn seed_backfill_base(database: &TestDatabase) {
    database.seed_terminal_evidence_identity_fixture().await;
    let hash = fixture_binary(database, 0);
    database
        .execute_batch(format!(
            "BEGIN;
             INSERT INTO rate_card (
                 id, name_key, name, description, model_kind, currency_code,
                 archived_at, revision, created_at, updated_at
             ) VALUES
                 (700, 'usd-backfill-cny', 'USD Backfill CNY', NULL, 'CHAT', 'CNY', NULL, 0, 1, 1),
                 (702, 'usd-backfill-usd', 'USD Backfill USD', NULL, 'CHAT', 'USD', NULL, 0, 1, 1),
                 (704, 'usd-backfill-jpy', 'USD Backfill JPY', NULL, 'CHAT', 'JPY', NULL, 0, 1, 1),
                 (706, 'usd-backfill-eur', 'USD Backfill EUR', NULL, 'CHAT', 'EUR', NULL, 0, 1, 1),
                 (708, 'usd-backfill-gbp', 'USD Backfill GBP', NULL, 'CHAT', 'GBP', NULL, 0, 1, 1);
             INSERT INTO rate_card_version (
                 id, rate_card_id, version_no, effective_from, pricing_schema_version,
                 pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
             ) VALUES
                 (701, 700, 1, 1, 1, '{{}}', {hash}, NULL, NULL, 1),
                 (703, 702, 1, 1, 1, '{{}}', {hash}, NULL, NULL, 1),
                 (705, 704, 1, 1, 1, '{{}}', {hash}, NULL, NULL, 1),
                 (707, 706, 1, 1, 1, '{{}}', {hash}, NULL, NULL, 1),
                 (709, 708, 1, 1, 1, '{{}}', {hash}, NULL, NULL, 1);
             COMMIT;"
        ))
        .await
        .expect("USD backfill rate-card fixture should persist");
}

async fn insert_rated_cost_fact(
    database: &TestDatabase,
    request_record_id: i64,
    created_at: i64,
    pricing_at: i64,
    currency_code: &str,
    amount_picos: i64,
    partial: bool,
) {
    let hash = fixture_binary(database, 0);
    let (rate_card_id, rate_card_version_id) = match currency_code {
        "CNY" => (700, 701),
        "USD" => (702, 703),
        "JPY" => (704, 705),
        "EUR" => (706, 707),
        "GBP" => (708, 709),
        other => panic!("unexpected fixture currency: {other}"),
    };
    let (rating_status, calculated_amount, known_subtotal) = if partial {
        (
            "PARTIALLY_RATED",
            "NULL".to_string(),
            amount_picos.to_string(),
        )
    } else {
        ("RATED", amount_picos.to_string(), "NULL".to_string())
    };
    let request_id = format!("00000000-0000-0000-0000-{request_record_id:012x}");
    database
        .execute_batch(format!(
            "BEGIN;
             INSERT INTO request_record (
                 record_id, request_id, api_key_id, api_key_version_id,
                 api_key_credential_id, operation, downstream_protocol, upstream_protocol,
                 stream_mode, requested_model_name, requested_model_namespace,
                 requested_model_variant, status, terminal_stage, visibility,
                 received_at, persisted_at, total_duration_ms,
                 upstream_request_sent_after_ms, first_response_body_after_ms,
                 first_token_after_ms
             ) VALUES (
                 {request_record_id}, '{request_id}', 101, 102, 103,
                 'GENERATION', 'OPENAI', 'OPENAI', 'NON_STREAMING', 'gateway-model',
                 'PHYSICAL', 'BASE', 'SUCCESS', 'upstream_response', 'body_started',
                 {created_at}, {created_at}, 100, 10, 20, 30
             );
             INSERT INTO request_record_detail (
                 request_record_id, evidence_schema_version, evidence_content_sha256,
                 downstream_route_id, upstream_outcome, actual_response_mode,
                 upstream_request_sent_at
             ) VALUES (
                 {request_record_id}, 14, {hash}, 'OPENAI_CHAT_COMPLETIONS',
                 'SUCCEEDED', 'NON_STREAMING', {pricing_at}
             );
             INSERT INTO cost_fact (
                 request_record_id, fact_schema_version, detail_schema_version,
                 pricing_schema_version, pricing_engine_version, billing_mode,
                 non_billable_reason, rating_status, context_state, pricing_at,
                 rate_card_id, rate_card_version_id, selected_price_profile,
                 pricing_adjustment_id, currency_code, calculated_amount_picos,
                 known_subtotal_amount_picos, input_fingerprint, detail_sha256,
                 detail_payload, created_at
             ) VALUES (
                 {request_record_id}, 1, 1, 1, 1, 'METERED', NULL,
                 '{rating_status}', 'RESOLVED', {pricing_at}, {rate_card_id},
                 {rate_card_version_id}, 'STANDARD', NULL, '{currency_code}',
                 {calculated_amount}, {known_subtotal}, {hash}, {hash}, '{{}}',
                 {created_at}
             );
             COMMIT;"
        ))
        .await
        .expect("rated CostFact fixture should persist");
}

async fn insert_not_billable_cost_fact(
    database: &TestDatabase,
    request_record_id: i64,
    created_at: i64,
) {
    let hash = fixture_binary(database, 0);
    let request_id = format!("00000000-0000-0000-0000-{request_record_id:012x}");
    database
        .execute_batch(format!(
            "BEGIN;
             INSERT INTO request_record (
                 record_id, request_id, api_key_id, api_key_version_id,
                 api_key_credential_id, operation, downstream_protocol, stream_mode,
                 requested_model_name, requested_model_namespace, requested_model_variant,
                 status, terminal_stage, visibility, error_code, received_at, persisted_at,
                 total_duration_ms
             ) VALUES (
                 {request_record_id}, '{request_id}', 101, 102, 103, 'GENERATION',
                 'OPENAI', 'UNKNOWN', 'gateway-model', 'PHYSICAL', 'BASE', 'ERROR',
                 'governance', 'not_visible', 'not_billable', {created_at}, {created_at}, 0
             );
             INSERT INTO cost_fact (
                 request_record_id, fact_schema_version, detail_schema_version,
                 pricing_schema_version, pricing_engine_version, billing_mode,
                 non_billable_reason, rating_status, context_state, pricing_at,
                 rate_card_id, rate_card_version_id, selected_price_profile,
                 pricing_adjustment_id, currency_code, calculated_amount_picos,
                 known_subtotal_amount_picos, input_fingerprint, detail_sha256,
                 detail_payload, created_at
             ) VALUES (
                 {request_record_id}, 1, 1, NULL, 1, 'FREE', 'MODEL_FREE',
                 'NOT_BILLABLE', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
                 NULL, {hash}, {hash}, '{{}}', {created_at}
             );
             COMMIT;"
        ))
        .await
        .expect("non-billable CostFact fixture should persist");
}

async fn insert_fx_fact(
    database: &TestDatabase,
    observation_id: i64,
    fact_id: i64,
    ordinal_byte: u8,
    base_currency: &str,
    numerator: i64,
    denominator: i64,
    observed_at: i64,
    effective_at: i64,
) {
    let idempotency = fixture_binary(database, ordinal_byte);
    database
        .execute_batch(format!(
            "BEGIN;
             INSERT INTO fx_rate_observation (
                 id, kind, provider, provider_date, published_at, observed_at,
                 server_local_date, idempotency_sha256, raw_sha256, manual_reason
             ) VALUES (
                 {observation_id}, 'MANUAL', NULL, NULL, NULL, {observed_at},
                 '2026-09-15', {idempotency}, NULL, 'USD backfill fixture'
             );
             INSERT INTO fx_rate_fact (
                 id, observation_id, ordinal, base_currency, quote_currency,
                 rate_numerator, rate_denominator, derivation,
                 parent_fact_id_a, parent_fact_id_b, effective_at
             ) VALUES (
                 {fact_id}, {observation_id}, 0, '{base_currency}', 'USD',
                 {numerator}, {denominator}, 'DIRECT', NULL, NULL, {effective_at}
             );
             COMMIT;"
        ))
        .await
        .expect("historical FX fixture should persist");
}

fn realtime_usd_fact(request_record_id: i64, amount_picos: i64, pricing_at: i64) -> UsdCostFact {
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Complete,
        Some(currency("USD")),
        Some(amount_picos),
        pricing_at,
        RatingFingerprint::from_bytes([0; 32]),
        [0; 32],
    )
    .unwrap();
    let valuation = UsdValuation::from_source(
        &source,
        Some(UsdFxSnapshot::same_currency(pricing_at).unwrap()),
    )
    .unwrap();
    UsdCostFact::try_new(
        request_record_id,
        source,
        valuation,
        UsdCaptureSource::Realtime,
        9_000,
    )
    .unwrap()
}

async fn start_backfill_run(
    database: &TestDatabase,
    run_id: &str,
    started_at: i64,
) -> CostUsdBackfillRun {
    let upper = CostUsdBackfillRunRepository::capture_scan_upper_bound(database.runtime().as_ref())
        .await
        .unwrap()
        .expect("backfill fixture should have a CostFact upper bound");
    CostUsdBackfillRunRepository::start(
        database.runtime().as_ref(),
        StartCostUsdBackfillInput {
            run_id: run_id.to_string(),
            scan_upper_created_at: upper.created_at,
            scan_upper_request_record_id: upper.request_record_id,
            started_at,
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn latest_backfill_run_returns_the_most_recent_terminal_or_running_run() {
    let database = TestDatabase::new_sqlite_default("cost-usd-backfill-latest.sqlite").await;
    seed_backfill_base(&database).await;
    insert_rated_cost_fact(&database, 1_201, 120, 1_000, "USD", 7, false).await;

    let first = start_backfill_run(&database, "10000000-0000-4000-8000-000000000201", 2_000).await;
    CostUsdBackfillRunRepository::mark_interrupted(
        database.runtime().as_ref(),
        &first.run_id,
        2_001,
    )
    .await
    .unwrap();
    let second = start_backfill_run(&database, "10000000-0000-4000-8000-000000000202", 2_002).await;

    assert_eq!(
        CostUsdBackfillRunRepository::latest(database.runtime().as_ref())
            .await
            .unwrap()
            .unwrap()
            .run_id,
        second.run_id
    );
}

#[tokio::test]
async fn sqlite_backfill_uses_historical_cutoffs_and_preserves_realtime_facts() {
    let database = TestDatabase::new_sqlite_default("cost-usd-backfill-cutoffs.sqlite").await;
    seed_backfill_base(&database).await;
    insert_fx_fact(&database, 800, 810, 1, "CNY", 1, 4, 800, 800).await;
    insert_fx_fact(&database, 801, 811, 2, "CNY", 1, 2, 900, 900).await;
    insert_fx_fact(&database, 802, 812, 3, "JPY", 1, 3, 2_000, 2_000).await;
    insert_fx_fact(&database, 803, 813, 4, "EUR", 1, 4, 1_500, 900).await;

    insert_rated_cost_fact(&database, 1_101, 100, 1_000, "CNY", 1_000, false).await;
    insert_rated_cost_fact(&database, 1_102, 101, 1_000, "JPY", 2_000, false).await;
    insert_rated_cost_fact(&database, 1_103, 102, 1_000, "EUR", 3_000, false).await;
    insert_rated_cost_fact(&database, 1_104, 103, 1_000, "GBP", 4_000, false).await;
    insert_rated_cost_fact(&database, 1_105, 104, 1_000, "USD", 777, false).await;
    insert_not_billable_cost_fact(&database, 1_106, 105).await;
    insert_rated_cost_fact(&database, 1_107, 106, 1_000, "CNY", 900, true).await;
    insert_rated_cost_fact(&database, 1_108, 107, 1_000, "USD", 333, false).await;
    CostUsdFactRepository::insert_once(
        database.runtime().as_ref(),
        &realtime_usd_fact(1_108, 333, 1_000),
    )
    .await
    .unwrap();

    let run = start_backfill_run(&database, "10000000-0000-4000-8000-000000000001", 2_000).await;
    assert_eq!(run.status, CostUsdBackfillStatus::Running);

    let batch = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id.clone(),
            batch_size: 20,
            processed_at: 2_001,
        },
    )
    .await
    .unwrap();
    assert_eq!(batch.selected_count, 7);
    assert_eq!(batch.succeeded_count, 3);
    assert_eq!(batch.skipped_count, 4);
    assert_eq!(batch.run.scanned_count, 7);
    assert_eq!(batch.run.cursor_created_at, Some(106));
    assert_eq!(batch.run.cursor_request_record_id, Some(1_107));

    let cny = CostUsdFactRepository::load(database.runtime().as_ref(), 1_101)
        .await
        .unwrap()
        .unwrap()
        .fact;
    assert_eq!(cny.usd_amount_picos(), 500);
    assert_eq!(cny.fx().fact_id(), Some(811));
    assert_eq!(cny.capture_source(), UsdCaptureSource::HistoricalBackfill);
    assert_eq!(cny.source().coverage(), UsdCostCoverage::Complete);

    let partial = CostUsdFactRepository::load(database.runtime().as_ref(), 1_107)
        .await
        .unwrap()
        .unwrap()
        .fact;
    assert_eq!(partial.usd_amount_picos(), 450);
    assert_eq!(partial.source().coverage(), UsdCostCoverage::Partial);
    let usd = CostUsdFactRepository::load(database.runtime().as_ref(), 1_105)
        .await
        .unwrap()
        .unwrap()
        .fact;
    assert_eq!(usd.usd_amount_picos(), 777);
    assert_eq!(usd.fx().fact_id(), None);
    assert_eq!(usd.capture_source(), UsdCaptureSource::HistoricalBackfill);

    for request_record_id in [1_102, 1_103, 1_104, 1_106] {
        assert!(
            CostUsdFactRepository::load(database.runtime().as_ref(), request_record_id)
                .await
                .unwrap()
                .is_none(),
            "unavailable historical FX must not become a zero USD fact"
        );
    }
    let realtime = CostUsdFactRepository::load(database.runtime().as_ref(), 1_108)
        .await
        .unwrap()
        .unwrap()
        .fact;
    assert_eq!(realtime.usd_amount_picos(), 333);
    assert_eq!(realtime.capture_source(), UsdCaptureSource::Realtime);

    let completed = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id,
            batch_size: 20,
            processed_at: 2_002,
        },
    )
    .await
    .unwrap();
    assert_eq!(completed.selected_count, 0);
    assert_eq!(completed.run.status, CostUsdBackfillStatus::Completed);
    assert_eq!(completed.run.cursor_created_at, Some(106));
    assert_eq!(completed.run.cursor_request_record_id, Some(1_107));
    assert_eq!(completed.run.finished_at, Some(2_002));
}

#[tokio::test]
async fn sqlite_backfill_is_keyset_bounded_and_late_rows_wait_for_the_next_run() {
    let database = TestDatabase::new_sqlite_default("cost-usd-backfill-keyset.sqlite").await;
    seed_backfill_base(&database).await;
    for (offset, request_record_id) in [1_201, 1_202, 1_203].into_iter().enumerate() {
        insert_rated_cost_fact(
            &database,
            request_record_id,
            100 + offset as i64,
            1_000,
            "USD",
            100 + offset as i64,
            false,
        )
        .await;
    }
    let run = start_backfill_run(&database, "10000000-0000-4000-8000-000000000002", 3_000).await;
    let invalid_batch = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id.clone(),
            batch_size: MAX_COST_USD_BACKFILL_BATCH_SIZE + 1,
            processed_at: 3_000,
        },
    )
    .await;
    assert!(matches!(
        invalid_batch,
        Err(CostUsdRepositoryError::InvalidBackfillBatchSize)
    ));
    let conflict = CostUsdBackfillRunRepository::start(
        database.runtime().as_ref(),
        StartCostUsdBackfillInput {
            run_id: "10000000-0000-4000-8000-000000000003".to_string(),
            scan_upper_created_at: run.scan_upper_created_at,
            scan_upper_request_record_id: run.scan_upper_request_record_id,
            started_at: 3_001,
        },
    )
    .await;
    assert!(matches!(
        conflict,
        Err(CostUsdRepositoryError::BackfillAlreadyRunning)
    ));

    let first = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id.clone(),
            batch_size: 1,
            processed_at: 3_010,
        },
    )
    .await
    .unwrap();
    assert_eq!(first.selected_count, 1);
    assert_eq!(first.succeeded_request_record_ids, vec![1_201]);
    assert_eq!(first.run.cursor_request_record_id, Some(1_201));

    insert_rated_cost_fact(&database, 1_204, 200, 1_000, "USD", 400, false).await;
    for (processed_at, expected_id) in [(3_011, 1_202), (3_012, 1_203)] {
        let result = CostUsdBackfillRunRepository::process_batch(
            database.runtime().as_ref(),
            ProcessCostUsdBackfillBatchInput {
                run_id: run.run_id.clone(),
                batch_size: 1,
                processed_at,
            },
        )
        .await
        .unwrap();
        assert_eq!(result.selected_count, 1);
        assert_eq!(result.run.cursor_request_record_id, Some(expected_id));
    }
    let completed = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id,
            batch_size: 1,
            processed_at: 3_013,
        },
    )
    .await
    .unwrap();
    assert_eq!(completed.run.status, CostUsdBackfillStatus::Completed);
    assert!(
        CostUsdFactRepository::load(database.runtime().as_ref(), 1_204)
            .await
            .unwrap()
            .is_none(),
        "a CostFact inserted after the scan upper bound must wait for a new run"
    );

    let next_run =
        start_backfill_run(&database, "10000000-0000-4000-8000-000000000004", 4_000).await;
    let repaired = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: next_run.run_id,
            batch_size: 500,
            processed_at: 4_001,
        },
    )
    .await
    .unwrap();
    assert_eq!(repaired.selected_count, 1);
    assert_eq!(repaired.succeeded_count, 1);
    assert_eq!(repaired.succeeded_request_record_ids, vec![1_204]);
    assert_eq!(repaired.run.cursor_request_record_id, Some(1_204));
}

#[tokio::test]
async fn sqlite_backfill_terminal_recovery_states_are_idempotent_and_safe() {
    let database =
        TestDatabase::new_sqlite_default("cost-usd-backfill-terminal-states.sqlite").await;
    seed_backfill_base(&database).await;
    insert_rated_cost_fact(&database, 1_601, 100, 1_000, "USD", 100, false).await;

    let run = start_backfill_run(&database, "10000000-0000-4000-8000-000000000009", 9_000).await;
    let interrupted =
        CostUsdBackfillRunRepository::interrupt_running(database.runtime().as_ref(), 9_001)
            .await
            .unwrap();
    assert_eq!(interrupted, vec![run.run_id.clone()]);
    let interrupted_row =
        CostUsdBackfillRunRepository::load(database.runtime().as_ref(), run.run_id.clone())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(interrupted_row.status, CostUsdBackfillStatus::Interrupted);
    assert_eq!(interrupted_row.finished_at, Some(9_001));

    let retry = start_backfill_run(&database, "10000000-0000-4000-8000-00000000000a", 9_010).await;
    assert!(
        CostUsdBackfillRunRepository::mark_failed(
            database.runtime().as_ref(),
            retry.run_id.clone(),
            9_011,
            "USD_BACKFILL_INTEGRITY_FAILED",
        )
        .await
        .unwrap()
    );
    let failed = CostUsdBackfillRunRepository::load(database.runtime().as_ref(), retry.run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, CostUsdBackfillStatus::Failed);
    assert_eq!(
        failed.error_code.as_deref(),
        Some("USD_BACKFILL_INTEGRITY_FAILED")
    );
    assert_eq!(failed.finished_at, Some(9_011));
    assert!(
        !CostUsdBackfillRunRepository::mark_interrupted(
            database.runtime().as_ref(),
            run.run_id,
            9_012,
        )
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn sqlite_backfill_rolls_back_facts_and_cursor_when_a_batch_errors() {
    let database = TestDatabase::new_sqlite_default("cost-usd-backfill-rollback.sqlite").await;
    seed_backfill_base(&database).await;
    insert_fx_fact(&database, 820, 830, 5, "CNY", 1, 2, 800, 800).await;
    insert_fx_fact(&database, 821, 831, 6, "CNY", 2, 4, 900, 900).await;
    insert_rated_cost_fact(&database, 1_301, 100, 900, "CNY", 1_000, false).await;
    insert_rated_cost_fact(&database, 1_302, 101, 1_000, "CNY", 1_000, false).await;

    let run = start_backfill_run(&database, "10000000-0000-4000-8000-000000000005", 5_000).await;
    let result = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id.clone(),
            batch_size: 2,
            processed_at: 5_001,
        },
    )
    .await;
    assert!(matches!(result, Err(CostUsdRepositoryError::Integrity(_))));
    assert!(
        CostUsdFactRepository::load(database.runtime().as_ref(), 1_301)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        CostUsdFactRepository::load(database.runtime().as_ref(), 1_302)
            .await
            .unwrap()
            .is_none()
    );
    let unchanged = CostUsdBackfillRunRepository::load(database.runtime().as_ref(), run.run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged.status, CostUsdBackfillStatus::Running);
    assert_eq!(unchanged.cursor_created_at, None);
    assert_eq!(unchanged.cursor_request_record_id, None);
    assert_eq!(unchanged.scanned_count, 0);
    assert_eq!(unchanged.succeeded_count, 0);
    assert_eq!(unchanged.skipped_count, 0);
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres_backfill_matches_sqlite_cutoff_and_cursor_contract() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    seed_backfill_base(&database).await;
    insert_fx_fact(&database, 840, 850, 7, "CNY", 1, 2, 900, 900).await;
    insert_rated_cost_fact(&database, 1_401, 100, 1_000, "CNY", 1_000, false).await;
    insert_rated_cost_fact(&database, 1_402, 101, 1_000, "USD", 777, false).await;

    let upper = CostUsdBackfillRunRepository::capture_scan_upper_bound(database.runtime().as_ref())
        .await
        .unwrap()
        .unwrap();
    let runtime = database.runtime();
    let (left, right) = tokio::join!(
        CostUsdBackfillRunRepository::start(
            runtime.as_ref(),
            StartCostUsdBackfillInput {
                run_id: "10000000-0000-4000-8000-000000000006".to_string(),
                scan_upper_created_at: upper.created_at,
                scan_upper_request_record_id: upper.request_record_id,
                started_at: 6_000,
            },
        ),
        CostUsdBackfillRunRepository::start(
            runtime.as_ref(),
            StartCostUsdBackfillInput {
                run_id: "10000000-0000-4000-8000-000000000007".to_string(),
                scan_upper_created_at: upper.created_at,
                scan_upper_request_record_id: upper.request_record_id,
                started_at: 6_000,
            },
        ),
    );
    let run = match (left, right) {
        (Ok(run), Err(_)) | (Err(_), Ok(run)) => run,
        (left, right) => {
            panic!("concurrent backfill starts must have one winner: {left:?}, {right:?}")
        }
    };
    let run_id = run.run_id.clone();
    let result = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run_id.clone(),
            batch_size: 1,
            processed_at: 6_001,
        },
    )
    .await
    .unwrap();
    assert_eq!(result.selected_count, 1);
    assert_eq!(result.succeeded_count, 1);
    assert_eq!(result.run.cursor_request_record_id, Some(1_401));
    assert_eq!(
        CostUsdFactRepository::load(database.runtime().as_ref(), 1_401)
            .await
            .unwrap()
            .unwrap()
            .fact
            .usd_amount_picos(),
        500
    );
    let second = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run_id.clone(),
            batch_size: 1,
            processed_at: 6_002,
        },
    )
    .await
    .unwrap();
    assert_eq!(second.run.cursor_request_record_id, Some(1_402));
    let completed = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id,
            batch_size: 1,
            processed_at: 6_003,
        },
    )
    .await
    .unwrap();
    assert_eq!(completed.run.status, CostUsdBackfillStatus::Completed);

    insert_fx_fact(&database, 860, 870, 8, "CNY", 1, 2, 800, 800).await;
    insert_fx_fact(&database, 861, 871, 9, "CNY", 2, 4, 900, 900).await;
    insert_rated_cost_fact(&database, 1_501, 100, 900, "CNY", 1_000, false).await;
    insert_rated_cost_fact(&database, 1_502, 101, 1_000, "CNY", 1_000, false).await;

    let run = start_backfill_run(&database, "10000000-0000-4000-8000-000000000008", 8_000).await;
    let result = CostUsdBackfillRunRepository::process_batch(
        database.runtime().as_ref(),
        ProcessCostUsdBackfillBatchInput {
            run_id: run.run_id.clone(),
            batch_size: 2,
            processed_at: 8_001,
        },
    )
    .await;
    assert!(matches!(result, Err(CostUsdRepositoryError::Integrity(_))));
    assert!(
        CostUsdFactRepository::load(database.runtime().as_ref(), 1_501)
            .await
            .unwrap()
            .is_none()
    );
    let unchanged = CostUsdBackfillRunRepository::load(database.runtime().as_ref(), run.run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged.status, CostUsdBackfillStatus::Running);
    assert_eq!(unchanged.cursor_request_record_id, None);
    assert_eq!(unchanged.scanned_count, 0);
}
