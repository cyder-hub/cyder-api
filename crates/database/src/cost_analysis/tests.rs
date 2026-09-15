use super::*;

use cyder_domain::{
    cost::analysis::{
        COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1, CostAnalysisMeasureDetailV1,
        encode_cost_analysis_measure_detail,
    },
    request_evidence::EvidenceEnvelopeV11,
};

use crate::{
    TestDatabase,
    request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
};

async fn insert_request(database: &TestDatabase, suffix: u64, received_at: i64) -> i64 {
    let request_id = format!("75ca0000-0000-4000-8000-{suffix:012x}");
    let record = success_record_fixture(&request_id, received_at);
    let envelope =
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .unwrap();
    match RequestRecordRepository::persist_envelope(database, &envelope)
        .await
        .unwrap()
    {
        PersistOutcome::Inserted {
            request_record_id, ..
        }
        | PersistOutcome::AlreadyPersisted { request_record_id } => request_record_id,
        outcome => panic!("unexpected RequestRecord persistence outcome: {outcome:?}"),
    }
}

fn projection(
    request_record_id: i64,
    epoch: i64,
    fingerprint: u8,
    projected_at: i64,
) -> ProjectedCostAnalysisRequest {
    let detail = CostAnalysisMeasureDetailV1::try_new(None, Vec::new()).unwrap();
    let detail = encode_cost_analysis_measure_detail(&detail).unwrap();
    ProjectedCostAnalysisRequest {
        parent: CostAnalysisRequestProjectionRow {
            request_record_id,
            projection_epoch: epoch,
            source_presence_mask: 0,
            source_fingerprint: vec![fingerprint; 32],
            source_changed_at: 10,
            projected_at,
            cost_event_at: 5,
            api_key_id: 61,
            provider_id: None,
            model_id: None,
            source_id: None,
            logical_model_id: None,
            requested_model_namespace: "PHYSICAL".into(),
            requested_model_variant: "BASE".into(),
            downstream_protocol: "OPENAI".into(),
            upstream_protocol: None,
            model_kind: None,
            request_status: "SUCCESS".into(),
            upstream_dispatched: false,
            usage_billability: None,
            usage_completeness: None,
            usage_finality: None,
            rating_status: None,
            local_currency_code: None,
        },
        measure: CostAnalysisMeasureProjectionRow {
            request_record_id,
            token_uncached_input_quantity: None,
            token_uncached_input_source: None,
            token_cache_write_quantity: None,
            token_cache_write_source: None,
            token_cache_read_quantity: None,
            token_cache_read_source: None,
            token_output_quantity: None,
            token_output_source: None,
            image_input_count_quantity: None,
            image_input_count_source: None,
            image_output_count_quantity: None,
            image_output_count_source: None,
            reasoning_output_tokens_quantity: None,
            reasoning_output_tokens_source: None,
            image_input_tokens_quantity: None,
            image_input_tokens_source: None,
            image_output_tokens_quantity: None,
            image_output_tokens_source: None,
            calculated_amount_picos: None,
            known_subtotal_amount_picos: None,
            reported_profile: "NONE".into(),
            reported_state: "NOT_CONFIGURED".into(),
            reported_currency_code: None,
            reported_amount_picos: None,
            detail_schema_version: i16::try_from(COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1)
                .unwrap(),
            detail_sha256: detail.digest().as_bytes().to_vec(),
            detail_payload: detail.payload().to_string(),
            usd_coverage: None,
            usd_amount_picos: None,
            usd_capture_source: None,
        },
    }
}

fn rebuilding_state(
    current: &CostAnalysisProjectionStateRow,
    started_at: i64,
) -> CostAnalysisProjectionStateRow {
    let mut state = current.clone();
    state.active_epoch += 1;
    state.mode = "REBUILDING".into();
    state.health = "DEGRADED".into();
    state.last_rebuild_started_at = Some(started_at);
    state.last_rebuild_completed_at = None;
    state.updated_at = started_at;
    state
}

#[tokio::test]
async fn sqlite_parent_measure_write_is_atomic_idempotent_and_explicitly_repairable() {
    let database = TestDatabase::new_sqlite_default("r99-cost-analysis-pair.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let request_record_id = insert_request(&database, 1, 1).await;
    let first = projection(request_record_id, 1, 1, 20);
    assert_eq!(
        CostAnalysisRepository::write_projection(&database, &first, DatabaseWorkload::Background,)
            .await
            .unwrap(),
        ProjectionWriteOutcome::Inserted
    );

    let mut replay = first.clone();
    replay.parent.projected_at = 99;
    assert_eq!(
        CostAnalysisRepository::write_projection(&database, &replay, DatabaseWorkload::Background,)
            .await
            .unwrap(),
        ProjectionWriteOutcome::NoOp
    );
    let changed = projection(request_record_id, 1, 2, 30);
    assert!(
        CostAnalysisRepository::write_projection(
            &database,
            &changed,
            DatabaseWorkload::Background,
        )
        .await
        .is_err()
    );
    assert_eq!(
        CostAnalysisRepository::repair_projection_content(
            &database,
            &changed,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap(),
        ProjectionWriteOutcome::Replaced
    );
    let stored = CostAnalysisRepository::load_projection(
        &database,
        request_record_id,
        DatabaseWorkload::Foreground,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(stored.parent.source_fingerprint, vec![2; 32]);

    let second_request = insert_request(&database, 2, 2).await;
    CostAnalysisRepository::fail_projection_write_after_parent_once_for_test(second_request);
    assert!(
        CostAnalysisRepository::write_projection(
            &database,
            &projection(second_request, 1, 3, 30),
            DatabaseWorkload::Background,
        )
        .await
        .is_err()
    );
    assert!(
        CostAnalysisRepository::load_projection(
            &database,
            second_request,
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .is_none()
    );
}

#[tokio::test]
async fn sqlite_rebuild_owner_blocks_old_writers_and_failed_generation_stays_unreadable() {
    let database = TestDatabase::new_sqlite_default("r99-cost-analysis-owner.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let request_record_id = insert_request(&database, 3, 3).await;
    let initial = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
        .await
        .unwrap();
    let rebuilding = rebuilding_state(&initial, 20);
    assert!(
        CostAnalysisRepository::begin_rebuild(
            &database,
            &initial,
            &rebuilding,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap()
    );
    assert_eq!(
        CostAnalysisRepository::write_projection(
            &database,
            &projection(request_record_id, 1, 1, 30),
            DatabaseWorkload::Background,
        )
        .await
        .unwrap(),
        ProjectionWriteOutcome::SkippedStaleEpoch
    );
    let owner = CostAnalysisRebuildOwner {
        active_epoch: 2,
        started_at: 20,
    };
    assert!(
        CostAnalysisRepository::write_rebuild_projection(
            &database,
            CostAnalysisRebuildOwner {
                active_epoch: 2,
                started_at: 19,
            },
            &projection(request_record_id, 2, 2, 30),
            DatabaseWorkload::Background,
        )
        .await
        .is_err()
    );
    CostAnalysisRepository::write_rebuild_projection(
        &database,
        owner,
        &projection(request_record_id, 2, 2, 30),
        DatabaseWorkload::Background,
    )
    .await
    .unwrap();
    let mut failed = rebuilding.clone();
    failed.mode = "REBUILD_FAILED".into();
    failed.health = "DEGRADED".into();
    failed.last_safe_error_code = Some("REBUILD_INJECTED_FAILURE".into());
    failed.updated_at = 40;
    assert!(
        CostAnalysisRepository::finish_rebuild(
            &database,
            owner,
            &failed,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap()
    );
    let failed_state = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
        .await
        .unwrap();
    assert_eq!(failed_state.mode, "REBUILD_FAILED");
    assert!(CostAnalysisRepository::ensure_readable_state(&failed_state).is_err());

    let repair = rebuilding_state(&failed_state, 50);
    assert!(
        CostAnalysisRepository::begin_rebuild(
            &database,
            &failed_state,
            &repair,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap()
    );
    let repair_owner = CostAnalysisRebuildOwner {
        active_epoch: repair.active_epoch,
        started_at: 50,
    };
    CostAnalysisRepository::write_rebuild_projection(
        &database,
        repair_owner,
        &projection(request_record_id, repair.active_epoch, 3, 60),
        DatabaseWorkload::Background,
    )
    .await
    .unwrap();
    let validation = CostAnalysisRepository::validate_rebuild(
        &database,
        repair.active_epoch,
        DatabaseWorkload::Background,
    )
    .await
    .unwrap();
    assert_eq!(validation.source_count, 1);
    assert_eq!(validation.projection_count, 1);
    assert_eq!(validation.measure_projection_count, 1);
    assert_eq!(validation.inconsistent_count, 0);
    assert_eq!(validation.orphan_measure_count, 0);
    let mut ready = repair.clone();
    ready.mode = "READY".into();
    ready.health = "HEALTHY".into();
    ready.last_rebuild_completed_at = Some(70);
    ready.updated_at = 70;
    assert!(
        CostAnalysisRepository::finish_rebuild(
            &database,
            repair_owner,
            &ready,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn sqlite_rebuild_compare_and_set_admits_only_one_owner() {
    let database = TestDatabase::new_sqlite_default("r99-cost-analysis-owner-cas.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let initial = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
        .await
        .unwrap();
    let first = rebuilding_state(&initial, 20);
    let second = rebuilding_state(&initial, 21);
    let (first_result, second_result) = tokio::join!(
        CostAnalysisRepository::begin_rebuild(
            &database,
            &initial,
            &first,
            DatabaseWorkload::Background,
        ),
        CostAnalysisRepository::begin_rebuild(
            &database,
            &initial,
            &second,
            DatabaseWorkload::Background,
        ),
    );
    assert_ne!(first_result.unwrap(), second_result.unwrap());
}

#[tokio::test]
#[ignore = "Task 29 runs this against dedicated PostgreSQL 17"]
async fn postgres17_shared_writer_and_exclusive_rebuild_gate_interleavings() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r99_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    database.seed_terminal_evidence_identity_fixture().await;
    let request_record_id = insert_request(&database, 4, 4).await;
    let initial = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
        .await
        .unwrap();
    let rebuilding = rebuilding_state(&initial, 20);
    assert!(
        CostAnalysisRepository::begin_rebuild(
            &database,
            &initial,
            &rebuilding,
            DatabaseWorkload::Background,
        )
        .await
        .unwrap()
    );
    assert_eq!(
        CostAnalysisRepository::write_projection(
            &database,
            &projection(request_record_id, initial.active_epoch, 1, 30),
            DatabaseWorkload::Background,
        )
        .await
        .unwrap(),
        ProjectionWriteOutcome::SkippedStaleEpoch
    );
}
