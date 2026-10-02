use cyder_database::{
    TestDatabase,
    query_v2::QueryV2Repository,
    statistics::{StatisticsIngestOutcome, StatisticsRepository},
};

const FIXTURE_SQL: &str = include_str!("fixtures/r102_query_v2.sql");

#[tokio::test]
async fn empty_database_completes_without_fabricating_freshness_or_lag() {
    let database = TestDatabase::new_sqlite_default("statistics-empty-recovery.sqlite").await;
    let progress = StatisticsRepository::scan_rebuild_batch(&database, 500, 1000)
        .await
        .unwrap();
    assert_eq!(progress.scanned, 0);
    assert!(progress.reached_upper_bound);
    let status = StatisticsRepository::projection_status(&database)
        .await
        .unwrap();
    assert_eq!(status.mode(), "READY");
    assert_eq!((status.pending_count, status.awaiting_usd_count), (0, 0));
    assert_eq!(status.data_updated_at, None);
    assert_eq!(status.last_success_at, Some(1000));
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_unsupported_epoch_cannot_look_ready_or_clear_existing_projection() {
    use cyder_database::statistics::StatisticsBucketRange;
    use cyder_domain::statistics::{MoneyMetric, StatisticsFilters};

    let database = TestDatabase::new_sqlite_default("statistics-unsupported-epoch.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    StatisticsRepository::ingest_request_participation(&database, 1001, 121000)
        .await
        .unwrap();
    let before = StatisticsRepository::lifetime(&database).await.unwrap();
    database
        .execute_batch(format!(
            "UPDATE statistics_rebuild_state SET schema_epoch={} WHERE id=1",
            database.statistics_schema_epoch() + 1
        ))
        .await
        .unwrap();
    assert!(
        StatisticsRepository::projection_status(&database)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::scan_rebuild_batch(&database, 1, 121001)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::start_full_rebuild(&database, 121001)
            .await
            .is_err()
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database).await.unwrap(),
        before
    );
    assert!(
        StatisticsRepository::request_snapshot(
            &database,
            0,
            180000,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
            vec![StatisticsBucketRange {
                start_ms: 0,
                end_ms: 180000
            }],
            5,
        )
        .await
        .is_err()
    );
    database
        .execute_batch(format!(
            "UPDATE statistics_rebuild_state SET schema_epoch={} WHERE id=1",
            database.statistics_schema_epoch()
        ))
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .schema_epoch,
        database.statistics_schema_epoch()
    );
    database.runtime().close_and_drain().await;
}

async fn drain_pending(database: &TestDatabase, now: i64) {
    for _ in 0..8 {
        let items = StatisticsRepository::pending_items(database, 500)
            .await
            .unwrap();
        if items.is_empty() {
            return;
        }
        for item in items {
            assert_ne!(
                StatisticsRepository::ingest_pending_item(database, &item, now)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Pending
            );
        }
    }
    panic!("durable statistics pending work did not drain");
}

#[tokio::test]
async fn sqlite_rebuild_cursor_recovers_history_and_reduces_lifetime_after_source_removal() {
    let database = TestDatabase::new_sqlite_default("statistics-recovery.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    for _ in 0..4 {
        StatisticsRepository::scan_rebuild_batch(&database, 1, 200000)
            .await
            .unwrap();
    }
    assert_eq!(
        StatisticsRepository::pending_items(&database, 500)
            .await
            .unwrap()
            .len(),
        8
    );
    assert!(
        !StatisticsRepository::complete_rebuild_if_drained(&database, 200001)
            .await
            .unwrap()
    );
    drain_pending(&database, 200002).await;
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(&database, 200003)
            .await
            .unwrap()
    );
    let status = StatisticsRepository::projection_status(&database)
        .await
        .unwrap();
    assert_eq!(status.mode(), "LAGGING", "USD has not arrived yet");
    assert_eq!(status.pending_count, 0);
    assert_eq!(status.awaiting_usd_count, 2);
    assert_eq!(
        StatisticsRepository::lifetime(&database)
            .await
            .unwrap()
            .request_count,
        3
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database)
            .await
            .unwrap()
            .uncached_input_sum,
        10
    );
    for request_id in [1001, 1002] {
        QueryV2Repository::ensure_usd_projection(&database, request_id, 200004)
            .await
            .unwrap();
    }
    assert_eq!(
        StatisticsRepository::pending_items(&database, 500)
            .await
            .unwrap()
            .len(),
        2
    );
    drain_pending(&database, 200005).await;
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "READY"
    );
    StatisticsRepository::start_full_rebuild(&database, 300000)
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    database
        .execute_batch("DELETE FROM request_record WHERE record_id=1003")
        .await
        .unwrap();
    for _ in 0..2 {
        StatisticsRepository::scan_rebuild_batch(&database, 2, 300001)
            .await
            .unwrap();
    }
    drain_pending(&database, 300002).await;
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(&database, 300003)
            .await
            .unwrap()
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database)
            .await
            .unwrap()
            .request_count,
        2
    );
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "READY"
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_rebuild_cursor_and_pending_markers_match_sqlite() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_home_usage_accounting_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    database
        .execute_batch(FIXTURE_SQL.replace("X'", "'\\x"))
        .await
        .unwrap();
    StatisticsRepository::scan_rebuild_batch(&database, 2, 200000)
        .await
        .unwrap();
    database.runtime().close_and_drain().await;
    drop(database);
    let database = TestDatabase::from_existing_postgres(&url).await;
    database.execute_batch("BEGIN;
        INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
        VALUES(1004,'00000000-0000-0000-0000-000000001004',50,51,52,'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','SUCCESS','PRE_DISPATCH','not_visible',117000,200001,1,17,decode('04','hex'),decode('14','hex'));
        INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at)
        VALUES(1004,'REQUEST','NONE',1,decode('04','hex'),'PENDING',200001),(1004,'USAGE','NONE',1,decode('04','hex'),'PENDING',200001);
        COMMIT;").await.unwrap();
    StatisticsRepository::scan_rebuild_batch(&database, 2, 200001)
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::pending_items(&database, 500)
            .await
            .unwrap()
            .len(),
        10
    );
    drain_pending(&database, 200001).await;
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(&database, 200002)
            .await
            .unwrap()
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database)
            .await
            .unwrap()
            .request_count,
        4
    );
    for request_id in [1001, 1002] {
        QueryV2Repository::ensure_usd_projection(&database, request_id, 200003)
            .await
            .unwrap();
    }
    drain_pending(&database, 200004).await;
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "READY"
    );
    database.runtime().close_and_drain().await;
}
