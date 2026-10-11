//! Explicit 25->26 candidate fixtures; production registration stays at25.
use crate::fixture;
use cyder_database::{TestDatabase, statistics::StatisticsSummaryTestOptions};
use std::time::Duration;

fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    fixture::scalar(db, sql)
}
fn present(db: &TestDatabase) -> i64 {
    scalar(
        db,
        if db.backend() == cyder_database::runtime::DatabaseBackendKind::Sqlite {
            "SELECT COUNT(*) AS value FROM sqlite_master WHERE name='statistics_projection_summary_control' AND type='table'"
        } else {
            "SELECT COUNT(*) AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name='statistics_projection_summary_control'"
        },
    )
}
pub(super) fn audit(db: &TestDatabase) {
    audit_with_generation(db, 1);
}
pub(super) fn audit_with_generation(db: &TestDatabase, generation: i64) {
    assert_eq!(
        fixture::rows(
            db,
            "SELECT CASE WHEN initialized THEN '1' ELSE '0' END AS value FROM statistics_projection_summary_control WHERE id=1"
        ),
        ["1"]
    );
    assert_eq!(
        scalar(
            db,
            "SELECT COUNT(*) AS value FROM statistics_projection_summary_shard"
        ),
        16
    );
    assert_eq!(
        fixture::rows(
            db,
            "SELECT CAST(schema_epoch AS TEXT)||':'||CAST(generation AS TEXT) AS value FROM statistics_projection_summary_control"
        ),
        [format!("3:{generation}")]
    );
    for id in 0..16 {
        for (column, source) in [
            (
                "pending_count",
                format!(
                    "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE schema_epoch=3 AND status='PENDING' AND request_record_id%16={id}"
                ),
            ),
            (
                "awaiting_usd_count",
                format!(
                    "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE schema_epoch=3 AND status='AWAITING_USD' AND request_record_id%16={id}"
                ),
            ),
            (
                "ingested_count",
                format!(
                    "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE schema_epoch=3 AND status IN ('INGESTED','AWAITING_USD') AND request_record_id%16={id}"
                ),
            ),
            (
                "usd_mask_sum",
                format!(
                    "SELECT COALESCE(SUM(usd_mask),0) AS value FROM statistics_operations_money_state WHERE request_record_id%16={id}"
                ),
            ),
        ] {
            assert_eq!(
                scalar(
                    db,
                    &format!(
                        "SELECT {column} AS value FROM statistics_projection_summary_shard WHERE shard_id={id}"
                    )
                ),
                scalar(db, &source),
                "{column} shard{id}"
            );
        }
    }
}
async fn populated(sqlite: bool, count: usize) -> TestDatabase {
    let (db, ids) = fixture::populate_pinned25(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        count,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    fixture::driver::drain(&db).await;
    db
}
async fn preservation(sqlite: bool, count: usize) {
    let db = populated(sqlite, count).await;
    // Derived work states are controllable fixtures; source and financial bytes
    // were created through native persistence and are never rewritten here.
    db.execute_batch("UPDATE statistics_ingest_state SET status='PENDING' WHERE request_record_id=10002 AND family='REQUEST';").await.unwrap();
    let facts = fixture::observe::source_digest(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    let marker_rows = scalar(
        &db,
        "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE schema_epoch=3",
    ) as usize;
    let money_rows = scalar(
        &db,
        "SELECT COUNT(*) AS value FROM statistics_operations_money_state",
    ) as usize;
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
        ),
        25
    );
    let report = db
        .apply_candidate_statistics_summary(Default::default())
        .unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
        ),
        26
    );
    assert!(report.max_page_rows <= 500);
    assert_eq!(report.marker_rows, marker_rows);
    assert_eq!(report.money_rows, money_rows);
    assert_eq!(report.marker_pages, marker_rows.div_ceil(500));
    assert_eq!(report.money_pages, money_rows.div_ceil(500));
    if count == 1024 {
        assert_eq!(report.max_page_rows, 500);
        assert!(report.marker_pages > 1 && report.money_pages > 1);
    }
    audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    assert!(
        db.apply_candidate_statistics_summary(Default::default())
            .is_err()
    );
    println!(
        "OPT_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":if count==1024{"pagination"}else{"preservation"},"source_requests":count,"report":report,"facts":"preserved","existing_projection":"preserved","two_source_oracle":"equal","production_registration":25,"candidate_registration":26})
    );
    db.runtime().close_and_drain().await;
}
async fn rollback(sqlite: bool) {
    let db = populated(sqlite, 16).await;
    let facts = fixture::observe::source_digest(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    for options in [
        StatisticsSummaryTestOptions {
            budget: Some(Duration::ZERO),
            ..Default::default()
        },
        StatisticsSummaryTestOptions {
            fail_after_page: Some(1),
            ..Default::default()
        },
        StatisticsSummaryTestOptions {
            fail_after_page: Some(2),
            ..Default::default()
        },
    ] {
        assert!(db.apply_candidate_statistics_summary(options).is_err());
        assert_eq!(present(&db), 0);
        assert_eq!(
            scalar(
                &db,
                "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
            ),
            25
        );
        assert_eq!(fixture::observe::source_digest(&db), facts);
        assert_eq!(
            fixture::observe::existing_projection_digest(&db),
            projection
        );
    }
    db.apply_candidate_statistics_summary(Default::default())
        .unwrap();
    audit(&db);
    println!(
        "OPT_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"rollback","source_requests":16,"budget_zero":"DDL and registration rolled back","marker_page_failure":"rolled back","money_page_failure":"rolled back","retry":"equal oracle","facts":"preserved","existing_projection":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
async fn triggers(sqlite: bool) {
    let db = populated(sqlite, 16).await;
    db.apply_candidate_statistics_summary(Default::default())
        .unwrap();
    let facts = fixture::observe::source_digest(&db);
    let rev = |db: &TestDatabase| {
        scalar(
            db,
            "SELECT SUM(mutation_revision) AS value FROM statistics_projection_summary_shard",
        )
    };
    let original = rev(&db);
    db.execute_batch("UPDATE statistics_ingest_state SET status=status,source_fingerprint=source_fingerprint,ingested_at=ingested_at;UPDATE statistics_operations_money_state SET updated_at=updated_at,usd_mask=usd_mask;UPDATE statistics_rebuild_state SET updated_at=updated_at;").await.unwrap();
    assert_eq!(rev(&db), original);
    assert_eq!(
        scalar(
            &db,
            "SELECT rebuild_revision AS value FROM statistics_projection_summary_control"
        ),
        0
    );
    db.execute_batch("UPDATE statistics_ingest_state SET status='PENDING' WHERE request_record_id=10002 AND family='REQUEST';").await.unwrap();
    audit(&db);
    let after_status = rev(&db);
    assert!(after_status > original);
    let blob = if sqlite {
        "X'FFFF'"
    } else {
        "decode('ffff','hex')"
    };
    db.execute_batch(format!("UPDATE statistics_ingest_state SET source_fingerprint={blob} WHERE request_record_id=10002 AND family='REQUEST';")).await.unwrap();
    assert!(rev(&db) > after_status);
    audit(&db);
    let before = rev(&db);
    db.execute_batch("UPDATE statistics_ingest_state SET ingested_at=ingested_at+1 WHERE request_record_id=10002 AND family='REQUEST';").await.unwrap();
    assert!(rev(&db) > before);
    audit(&db);
    let before = rev(&db);
    let hash = if sqlite {
        "zeroblob(32)"
    } else {
        "decode(repeat('00',32),'hex')"
    };
    db.execute_batch(format!("UPDATE statistics_operations_money_state SET projection_fingerprint={hash} WHERE request_record_id=10002;")).await.unwrap();
    assert!(rev(&db) > before);
    audit(&db);
    db.execute_batch("UPDATE statistics_operations_money_state SET usd_mask=3,updated_at=updated_at+1 WHERE request_record_id=10002;").await.unwrap();
    audit(&db);
    db.execute_batch("DELETE FROM statistics_ingest_state WHERE request_record_id=10002 AND family='REQUEST';DELETE FROM statistics_operations_money_state WHERE request_record_id=10002;").await.unwrap();
    audit(&db);
    db.execute_batch("UPDATE statistics_rebuild_state SET updated_at=updated_at+1;")
        .await
        .unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT rebuild_revision AS value FROM statistics_projection_summary_control"
        ),
        1
    );
    let before_move = rev(&db);
    db.execute_batch("DELETE FROM statistics_ingest_state WHERE request_record_id=10003 AND family='USAGE';UPDATE statistics_ingest_state SET request_record_id=10003 WHERE request_record_id=10002 AND family='USAGE';").await.unwrap();
    assert!(
        rev(&db) >= before_move + 3,
        "delete plus both moved shards advance revision"
    );
    audit(&db);
    // INSERT coverage uses retained derivative values in this controlled
    // mutation fixture; it does not rewrite source or financial evidence.
    db.execute_batch("INSERT INTO statistics_ingest_state SELECT record_id,'REQUEST','NONE',3,evidence_content_sha256,'INGESTED',persisted_at FROM request_record WHERE record_id=10002;").await.unwrap();
    db.execute_batch(format!("INSERT INTO statistics_operations_money_state(request_record_id,source_fingerprint,projection_fingerprint,usd_mask,updated_at) VALUES(10002,{hash},{hash},0,1);")).await.unwrap();
    audit(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    let old_pending = scalar(
        &db,
        "SELECT pending_count AS value FROM statistics_projection_summary_shard WHERE shard_id=2",
    );
    db.execute_batch("UPDATE statistics_projection_summary_shard SET pending_count=9223372036854775807 WHERE shard_id=2;").await.unwrap();
    assert!(db.execute_batch(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES(10002,'USAGE','NONE',3,{hash},'PENDING',1);")).await.is_err());
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    db.execute_batch(format!("UPDATE statistics_projection_summary_shard SET pending_count={old_pending} WHERE shard_id=2;")).await.unwrap();
    let old_revision = scalar(
        &db,
        "SELECT mutation_revision AS value FROM statistics_projection_summary_shard WHERE shard_id=2",
    );
    db.execute_batch("UPDATE statistics_projection_summary_shard SET mutation_revision=9223372036854775807 WHERE shard_id=2;").await.unwrap();
    assert!(db.execute_batch(format!("UPDATE statistics_ingest_state SET source_fingerprint={hash} WHERE request_record_id=10002 AND family='REQUEST';")).await.is_err());
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    db.execute_batch(format!("UPDATE statistics_projection_summary_shard SET mutation_revision={old_revision} WHERE shard_id=2;")).await.unwrap();
    audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"triggers","source_requests":16,"two_source_oracle":"equal","no_op":"no revision","fingerprint_same_mask_time":"revision advanced","insert_update_delete":"equal","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_summary_candidate_preserves_existing_projection() {
    preservation(true, 16).await;
}
#[tokio::test]
async fn sqlite_summary_candidate_paginates_two_sources() {
    preservation(true, 1024).await;
}

async fn pagination_with_shared_request(sqlite: bool) {
    let db = populated(sqlite, 16).await;
    let hash = if sqlite {
        "zeroblob(32)"
    } else {
        "decode(repeat('00',32),'hex')"
    };
    // Rebuildable markers share one request across page boundaries in both
    // family and amount_kind. Epoch 2 has the same keys and must be excluded.
    db.execute_batch(format!(
        "DELETE FROM statistics_ingest_state;
         INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at)
         WITH RECURSIVE n(value) AS (SELECT 0 UNION ALL SELECT value+1 FROM n WHERE value<500),
         families(family,status) AS (VALUES('MONEY','PENDING'),('REQUEST','AWAITING_USD'),('USAGE','INGESTED')),
         epochs(schema_epoch) AS (VALUES(2),(3))
         SELECT 10002,family,CAST(value AS TEXT),schema_epoch,{hash},status,value FROM n CROSS JOIN families CROSS JOIN epochs;"
    ))
    .await
    .unwrap();
    let facts = fixture::observe::source_digest(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    let report = db
        .apply_candidate_statistics_summary(Default::default())
        .unwrap();
    assert_eq!(report.marker_rows, 1503);
    assert_eq!(report.marker_pages, 4);
    assert_eq!(report.max_page_rows, 500);
    audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_summary_candidate_paginates_shared_request_and_excludes_other_epochs() {
    pagination_with_shared_request(true).await;
}
#[tokio::test]
async fn sqlite_summary_candidate_budget_and_page_failure_roll_back() {
    rollback(true).await;
}
#[tokio::test]
async fn sqlite_summary_candidate_triggers_track_mutations() {
    triggers(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL17 summary candidate"]
async fn postgres17_summary_candidate_preserves_existing_projection() {
    preservation(false, 16).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL17 summary candidate"]
async fn postgres17_summary_candidate_paginates_two_sources() {
    preservation(false, 1024).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL17 summary candidate"]
async fn postgres17_summary_candidate_paginates_shared_request_and_excludes_other_epochs() {
    pagination_with_shared_request(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL17 summary candidate"]
async fn postgres17_summary_candidate_budget_and_page_failure_roll_back() {
    rollback(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL17 summary candidate"]
async fn postgres17_summary_candidate_triggers_track_mutations() {
    triggers(false).await;
}

async fn cascade(sqlite: bool) {
    let db = populated(sqlite, 16).await;
    db.apply_candidate_statistics_summary(Default::default())
        .unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT evidence_schema_version AS value FROM request_record WHERE record_id=3001"
        ),
        17
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM cost_fact WHERE request_record_id=3001"
        ),
        0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE request_record_id=3001"
        ),
        0
    );
    let finance = |db: &TestDatabase| {
        let mut value = crate::source_fixture::baseline::accounting::snapshot::finance(db);
        value.as_object_mut().unwrap().remove("requests");
        value.as_object_mut().unwrap().remove("totals");
        value
    };
    let before = finance(&db);
    let markers = scalar(
        &db,
        "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id=3001",
    );
    assert!(markers > 0);
    let revision = scalar(
        &db,
        "SELECT SUM(mutation_revision) AS value FROM statistics_projection_summary_shard",
    );
    db.execute_batch("DELETE FROM request_record WHERE record_id=3001;")
        .await
        .unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id=3001"
        ),
        0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM statistics_operations_money_state WHERE request_record_id=3001"
        ),
        0
    );
    assert!(
        scalar(
            &db,
            "SELECT SUM(mutation_revision) AS value FROM statistics_projection_summary_shard"
        ) >= revision + markers
    );
    assert_eq!(finance(&db), before);
    audit(&db);
    println!(
        "OPT_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"cascade","source_requests":16,"removed":"permitted legacy V17 record3001","native_v19_v20":"immutable protections retained","financial_facts":"preserved","two_source_oracle":"equal"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_summary_candidate_tracks_permitted_legacy_cascade() {
    cascade(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated loopback PostgreSQL17 summary candidate"]
async fn postgres17_summary_candidate_tracks_permitted_legacy_cascade() {
    cascade(false).await;
}
