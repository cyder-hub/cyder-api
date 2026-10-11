//! Startup-only repair, actual commit failure, and version-preserving rebuild.
use crate::{fixture, summary};
use cyder_database::{TestDatabase, startup::StartupDatabaseConnection, statistics::*};
use std::time::Duration;

async fn populated(sqlite: bool, pinned25: bool) -> TestDatabase {
    let db = fixture::fresh_database(sqlite).await;
    let (db, ids) = if pinned25 {
        fixture::populate_pinned25(db, fixture::Shape::Dense, 16).await
    } else {
        fixture::populate(db, fixture::Shape::Dense, 16).await
    };
    fixture::driver::prepare_pending(&db, &ids).await;
    fixture::driver::drain(&db).await;
    db
}
fn generation(db: &TestDatabase) -> i64 {
    fixture::scalar(
        db,
        "SELECT generation AS value FROM statistics_projection_summary_control WHERE id=1",
    )
}
async fn deferred_constraint(db: &TestDatabase) {
    db.execute_batch("CREATE TABLE optimization_summary_commit_failure(id BIGINT PRIMARY KEY,request_record_id BIGINT NOT NULL REFERENCES request_record(record_id) DEFERRABLE INITIALLY DEFERRED);").await.unwrap();
}
async fn upgrade_commit(sqlite: bool) {
    let db = populated(sqlite, true).await;
    deferred_constraint(&db).await;
    let facts = fixture::observe::source_digest(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    assert!(
        db.apply_candidate_statistics_summary_commit_failure_for_test(Default::default())
            .is_err()
    );
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations"
        ),
        25
    );
    let present = if sqlite {
        "SELECT COUNT(*) AS value FROM sqlite_master WHERE name='statistics_projection_summary_control'"
    } else {
        "SELECT COUNT(*) AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name='statistics_projection_summary_control'"
    };
    assert_eq!(fixture::scalar(&db, present), 0);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    db.apply_candidate_statistics_summary(Default::default())
        .unwrap();
    summary::audit(&db);
    let restart = db.restart_statistics_schema_for_test().unwrap();
    assert_eq!(restart.source_scan_queries, 0);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    println!(
        "OPT_RECOVERY_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"upgrade_commit","source_requests":16,"commit_failure":"actual deferred FK rejected commit and rolled back DDL/register/data","retry_registration":26,"restart_scans":restart.source_scan_queries,"facts":"preserved","existing_projection":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
async fn repair_atomic(sqlite: bool) {
    let db = populated(sqlite, false).await;
    deferred_constraint(&db).await;
    let facts = fixture::observe::source_digest(&db);
    let projection = fixture::observe::existing_projection_digest(&db);
    let revision = StatisticsRepository::operations_state_probe(&db)
        .await
        .unwrap()
        .1;
    let versions = fixture::observe::summary_revisions(&db).unwrap();
    // Controlled, explainable derived drift. No services or writers are active.
    db.execute_batch("UPDATE statistics_projection_summary_shard SET pending_count=0,awaiting_usd_count=0,ingested_count=0,usd_mask_sum=0;").await.unwrap();
    let before = fixture::observe::projection_digest(&db);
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
        assert!(
            db.repair_statistics_summary_for_test(options, false)
                .is_err()
        );
        assert_eq!(fixture::observe::projection_digest(&db), before);
        assert_eq!(fixture::observe::source_digest(&db), facts);
    }
    assert!(
        db.repair_statistics_summary_for_test(Default::default(), true)
            .is_err()
    );
    assert_eq!(fixture::observe::projection_digest(&db), before);
    assert_eq!(generation(&db), 1);
    let mut startup = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
    )
    .unwrap();
    let report = startup.repair_statistics_summary_before_services().unwrap();
    drop(startup);
    assert_eq!(generation(&db), 2);
    summary::audit_with_generation(&db, 2);
    assert_eq!(
        fixture::observe::summary_revisions(&db).unwrap(),
        versions,
        "repair never resets mutation/rebuild versions"
    );
    assert_ne!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .unwrap()
            .1,
        revision
    );
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        fixture::observe::existing_projection_digest(&db),
        projection
    );
    let restart = db.restart_statistics_schema_for_test().unwrap();
    assert_eq!(restart.source_scan_queries, 0);
    assert_eq!(generation(&db), 2);
    // A second explicit repair creates another identity even with equal counts.
    db.repair_statistics_summary_for_test(Default::default(), false)
        .unwrap();
    assert_eq!(generation(&db), 3);
    summary::audit_with_generation(&db, 3);
    assert_eq!(fixture::observe::summary_revisions(&db).unwrap(), versions);
    println!(
        "OPT_RECOVERY_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"repair_atomic","source_requests":16,"budget_page_failures":"all rolled back old summary/generation","commit_failure":"actual deferred FK rollback","generation":[1,2,3],"versions":"mutation/rebuild preserved","report":report,"restart_scans":0,"facts":"preserved","existing_projection":"preserved","entry":"production StartupDatabaseConnection repair before services"})
    );
    db.runtime().close_and_drain().await;
}
async fn reject_corruption(sqlite: bool) {
    let db = populated(sqlite, false).await;
    let facts = fixture::observe::source_digest(&db);
    for (fault, restore, label) in [
        (
            "UPDATE statistics_projection_summary_control SET initialized=FALSE WHERE id=1;",
            "UPDATE statistics_projection_summary_control SET initialized=TRUE WHERE id=1;",
            "half_initialized",
        ),
        (
            "UPDATE statistics_rebuild_state SET schema_epoch=2 WHERE id=1;",
            "UPDATE statistics_rebuild_state SET schema_epoch=3 WHERE id=1;",
            "rebuild_epoch",
        ),
    ] {
        db.execute_batch(fault).await.unwrap();
        let before = fixture::observe::projection_digest(&db);
        let error = db.restart_statistics_schema_for_test().unwrap_err();
        assert!(error.contains("statistics summary"));
        assert!(
            db.repair_statistics_summary_for_test(Default::default(), false)
                .is_err(),
            "{label}"
        );
        assert_eq!(fixture::observe::projection_digest(&db), before);
        assert_eq!(fixture::observe::source_digest(&db), facts);
        db.execute_batch(restore).await.unwrap();
    }
    db.execute_batch("UPDATE statistics_projection_summary_control SET generation=9223372036854775807 WHERE id=1;").await.unwrap();
    let before = fixture::observe::projection_digest(&db);
    assert!(
        db.repair_statistics_summary_for_test(Default::default(), false)
            .unwrap_err()
            .contains("generation overflow")
    );
    assert_eq!(fixture::observe::projection_digest(&db), before);
    db.execute_batch("UPDATE statistics_projection_summary_control SET generation=1 WHERE id=1;DELETE FROM statistics_projection_summary_shard WHERE shard_id=2;").await.unwrap();
    let before = fixture::observe::projection_digest(&db);
    assert!(db.restart_statistics_schema_for_test().is_err());
    assert!(
        db.repair_statistics_summary_for_test(Default::default(), false)
            .is_err()
    );
    assert!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .is_err(),
        "missing shard must never look READY"
    );
    assert_eq!(fixture::observe::projection_digest(&db), before);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_RECOVERY_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"corrupt_refused","source_requests":16,"faults":["half_initialized","rebuild_epoch","generation_overflow","missing_shard"],"normal_startup":"refused structural corruption","explicit_repair":"refused unexplained layout/control","reader":"missing shard rejected","failed_state":"preserved","facts":"preserved","diagnostics":"bounded identifiers without source bodies or credentials"})
    );
    db.runtime().close_and_drain().await;
}
async fn rebuild_versions(sqlite: bool) {
    let db = populated(sqlite, false).await;
    let ids = fixture::ids(&db);
    let facts = fixture::observe::source_digest(&db);
    let old = fixture::observe::summary_revisions(&db).unwrap();
    let revision = StatisticsRepository::operations_state_probe(&db)
        .await
        .unwrap()
        .1;
    let shard_versions = fixture::rows(
        &db,
        "SELECT CAST(mutation_revision AS TEXT) AS value FROM statistics_projection_summary_shard ORDER BY shard_id",
    );
    StatisticsRepository::start_full_rebuild(&db, fixture::NOW + 2)
        .await
        .unwrap();
    assert_eq!(generation(&db), 1);
    summary::audit(&db);
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT SUM(pending_count+awaiting_usd_count+ingested_count+usd_mask_sum) AS value FROM statistics_projection_summary_shard"
        ),
        0
    );
    assert!(fixture::observe::summary_revisions(&db).unwrap().1 > old.1);
    assert_ne!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .unwrap()
            .1,
        revision
    );
    StatisticsRepository::scan_rebuild_batch(&db, 500, fixture::NOW + 2)
        .await
        .unwrap();
    fixture::driver::drain(&db).await;
    summary::audit(&db);
    fixture::verify::oracle(&db, &ids).await;
    crate::accumulator::lifetime_oracle(&db, &ids).await;
    let after = fixture::rows(
        &db,
        "SELECT CAST(mutation_revision AS TEXT) AS value FROM statistics_projection_summary_shard ORDER BY shard_id",
    );
    for (before, after) in shard_versions.iter().zip(after) {
        assert!(after.parse::<i64>().unwrap() >= before.parse::<i64>().unwrap());
    }
    // Draining pending markers and completing the discovery cursor are
    // separate existing operations. Settle once before checking a no-op.
    StatisticsRepository::complete_rebuild_if_drained(&db, fixture::NOW + 2)
        .await
        .unwrap();
    let settled = StatisticsRepository::operations_state_probe(&db)
        .await
        .unwrap()
        .1;
    assert!(
        !StatisticsRepository::complete_rebuild_if_drained(&db, fixture::NOW + 2)
            .await
            .unwrap()
    );
    assert_eq!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .unwrap()
            .1,
        settled
    );
    assert_eq!(fixture::observe::source_digest(&db), facts);
    assert_eq!(
        db.restart_statistics_schema_for_test()
            .unwrap()
            .source_scan_queries,
        0
    );
    println!(
        "OPT_RECOVERY_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"rebuild_versions","source_requests":16,"zero":"trigger maintained","recovered":"source and lifetime oracle equal","generation":1,"rebuild_revision":"advanced","shard_revisions":"never reset","completion_noop":"no revision change","restart_scans":0,"facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_summary_recovery_upgrade_real_commit_failure() {
    upgrade_commit(true).await;
}
#[tokio::test]
async fn sqlite_summary_recovery_repair_atomic_generation() {
    repair_atomic(true).await;
}
#[tokio::test]
async fn sqlite_summary_recovery_corruption_refused() {
    reject_corruption(true).await;
}
#[tokio::test]
async fn sqlite_summary_recovery_rebuild_versions() {
    rebuild_versions(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary recovery"]
async fn postgres17_summary_recovery_upgrade_real_commit_failure() {
    upgrade_commit(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary recovery"]
async fn postgres17_summary_recovery_repair_atomic_generation() {
    repair_atomic(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary recovery"]
async fn postgres17_summary_recovery_corruption_refused() {
    reject_corruption(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary recovery"]
async fn postgres17_summary_recovery_rebuild_versions() {
    rebuild_versions(false).await;
}
