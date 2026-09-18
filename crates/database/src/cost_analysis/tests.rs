use super::*;

use cyder_domain::cost::analysis::{
    COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1, CostAnalysisMeasureDetailV1,
    encode_cost_analysis_measure_detail,
};

use crate::{
    TestDatabase,
    request_record::{RequestRecordRepository, success_record_fixture},
};

async fn insert_request(database: &TestDatabase, suffix: u64, received_at: i64) -> i64 {
    let request_id = format!("75ca0000-0000-4000-8000-{suffix:012x}");
    let record = success_record_fixture(&request_id, received_at);
    RequestRecordRepository::insert(database, &record)
        .await
        .unwrap()
        .record_id()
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
            channel_type: None,
            api_id: None,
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

#[test]
fn reported_source_bit_is_not_a_current_projection_input() {
    let mut projected = projection(1, 1, 1, 20);
    validate_projection(&projected).unwrap();
    for mask in 4..=7 {
        projected.parent.source_presence_mask = mask;
        assert!(
            validate_projection(&projected).is_err(),
            "retired reported bit must not enter current Usage/Cost presence mask"
        );
    }
}

#[test]
fn projected_channel_api_is_closed_and_complete_without_live_configuration() {
    let mut projected = projection(1, 1, 1, 20);
    projected.parent.provider_id = Some(201);
    projected.parent.model_id = Some(301);
    projected.parent.channel_type = Some("OPENAI".into());
    projected.parent.api_id = Some("chat_completions".into());
    validate_projection(&projected).unwrap();
    for (channel, api) in [
        (Some("OPENAI"), None),
        (None, Some("chat_completions")),
        (Some("UNKNOWN_CHANNEL"), Some("chat_completions")),
        (Some("OPENAI"), Some("custom_path")),
        (Some("OPENAI"), Some("messages")),
    ] {
        projected.parent.channel_type = channel.map(str::to_owned);
        projected.parent.api_id = api.map(str::to_owned);
        assert!(validate_projection(&projected).is_err());
    }
    projected.parent.channel_type = None;
    projected.parent.api_id = None;
    projected.parent.upstream_dispatched = true;
    assert!(validate_projection(&projected).is_err());
}

#[tokio::test]
async fn current_cost_source_reads_frozen_api_and_rejects_corrupt_snapshot() {
    let database = TestDatabase::new_sqlite_default("cost-source-channel.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let id = insert_request(&database, 90, 1).await;
    let source =
        CostAnalysisRepository::load_source_batch(&database, &[id], DatabaseWorkload::Foreground)
            .await
            .unwrap();
    assert_eq!(source.query_count, 7);
    assert_eq!(source.snapshots.len(), 1);
    let api = source.snapshots[0].request.channel_api.as_ref().unwrap();
    assert_eq!(api.identity.provider_version_id(), 202);
    assert_eq!(api.identity.model_version_id(), 302);
    assert_eq!(api.identity.api().channel_type, ChannelType::Openai);
    assert_eq!(api.identity.api().api_id, ChannelApiId::ChatCompletions);
    assert!(source.snapshots[0].usage.is_some());
    assert!(matches!(
        source.snapshots[0].latest_cost_fact,
        LatestCostFactSource::Valid(_)
    ));
    let frozen = serde_json::to_value(&source.snapshots[0].request).unwrap();
    database.execute_batch(
        "BEGIN;INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at)
         VALUES(203,201,2,'new-channel',TRUE,'QUEUE','GEMINI',1,'{\"base_url_override\":null,\"use_proxy\":false}',2);
         UPDATE provider SET current_version_id=203,current_name='new-channel',revision=revision+1,deleted_at=2,updated_at=2 WHERE id=201;
         UPDATE model SET deleted_at=2,revision=revision+1,updated_at=2 WHERE id=301;
         UPDATE provider_credential SET secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL,is_enabled=FALSE,deleted_at=2,updated_at=2 WHERE id=501;COMMIT;"
    ).await.unwrap();
    let after =
        CostAnalysisRepository::load_source_batch(&database, &[id], DatabaseWorkload::Foreground)
            .await
            .unwrap();
    assert_eq!(
        serde_json::to_value(&after.snapshots[0].request).unwrap(),
        frozen
    );
    let corruption = format!(
        "UPDATE request_channel_api_snapshot SET patch_snapshot_sha256=zeroblob(32) WHERE request_record_id={id}"
    );
    assert!(
        database.execute_batch(corruption.clone()).await.is_err(),
        "ordinary writes must not corrupt the immutable snapshot"
    );
    // Explicit corruption fixture, scoped to this one temporary SQLite DB.
    database
        .execute_batch(format!(
            "DROP TRIGGER trg_immutable_channel_snapshot_update;{corruption}"
        ))
        .await
        .unwrap();
    assert!(
        CostAnalysisRepository::load_source_batch(&database, &[id], DatabaseWorkload::Foreground)
            .await
            .is_err()
    );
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
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_shared_writer_and_exclusive_rebuild_gate_interleavings() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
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
