//! Production status statement, bounded revisions, and indexed extrema.
use crate::{fixture, summary};
use cyder_database::{TestDatabase, statistics::*};
use cyder_domain::statistics::{
    StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
};

async fn cached_status_reads(sqlite: bool) {
    use cyder_database::runtime::DatabaseMeasurement;
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let original = StatisticsRepository::operations_state_probe(&db)
        .await
        .unwrap();
    // Warm the finite foreground pool, then observe actual backend cache events.
    for _ in 0..10 {
        assert_eq!(
            StatisticsRepository::operations_state_probe(&db)
                .await
                .unwrap(),
            original
        );
        StatisticsRepository::projection_status(&db).await.unwrap();
    }
    let measurement = DatabaseMeasurement::default();
    db.runtime().set_test_measurement(Some(measurement.clone()));
    for _ in 0..10 {
        assert_eq!(
            StatisticsRepository::operations_state_probe(&db)
                .await
                .unwrap(),
            original
        );
        let status = StatisticsRepository::projection_status(&db).await.unwrap();
        assert_eq!(status.pending_count, original.0.pending_count);
    }
    let observed = measurement.snapshot();
    db.runtime().set_test_measurement(None);
    assert_eq!(observed.cache_preparations, 0);
    assert_eq!(observed.writes, 0);
    assert_eq!(observed.query_errors, 0);
    // Reusing a SQL plan must still read new data and a new revision.
    StatisticsRepository::ingest_request_batch(&db, ids.clone(), fixture::NOW)
        .await
        .unwrap();
    let changed = StatisticsRepository::operations_state_probe(&db)
        .await
        .unwrap();
    assert!(changed.0.pending_count < original.0.pending_count);
    assert_ne!(changed.1, original.1);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    summary::audit(&db);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_cached_status_reads_observe_committed_changes() {
    cached_status_reads(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_cached_status_reads_observe_committed_changes() {
    cached_status_reads(false).await;
}

async fn read(db: &TestDatabase) -> (StatisticsProjectionStatus, String) {
    let (state, revision) = StatisticsRepository::operations_state_probe(db)
        .await
        .unwrap();
    summary::audit(db);
    assert!(revision.len() <= 448);
    for (field, value) in [
        ("PENDING", state.pending_count),
        ("AWAITING_USD", state.awaiting_usd_count),
    ] {
        assert_eq!(
            value,
            fixture::scalar(
                db,
                &format!(
                    "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE schema_epoch=3 AND status='{field}'"
                )
            )
        );
    }
    (state, revision)
}
async fn empty(sqlite: bool) {
    let db = fixture::fresh_database(sqlite).await;
    crate::source_fixture::start(&db).unwrap();
    db.refresh_statistics_schema_boundary();
    let (state, revision) = read(&db).await;
    assert_eq!(state.mode(), "BUILDING");
    assert_eq!(state.data_updated_at, None);
    StatisticsRepository::scan_rebuild_batch(&db, 500, fixture::NOW)
        .await
        .unwrap();
    // Empty discovery completes in scan_rebuild_batch itself.
    StatisticsRepository::complete_rebuild_if_drained(&db, fixture::NOW)
        .await
        .unwrap();
    let (ready, next) = read(&db).await;
    assert_eq!(ready.mode(), "READY");
    assert_eq!(ready.data_updated_at, None);
    assert_ne!(revision, next);
    assert_eq!(
        StatisticsRepository::projection_status(&db)
            .await
            .unwrap()
            .data_updated_at,
        None
    );
    println!(
        "OPT_READ_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"empty","state":"BUILDING then READY","data_updated_at":null,"revision":"advanced","source_requests":0})
    );
    db.runtime().close_and_drain().await;
}
async fn revision(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    fixture::driver::drain(&db).await;
    let facts = fixture::observe::source_digest(&db);
    let (before, revision) = read(&db).await;
    let hash = if sqlite {
        "zeroblob(32)"
    } else {
        "decode(repeat('00',32),'hex')"
    };
    db.execute_batch(format!("UPDATE statistics_operations_money_state SET projection_fingerprint={hash} WHERE request_record_id=10002;")).await.unwrap();
    let (same_time, changed) = read(&db).await;
    assert_eq!(same_time, before);
    assert_ne!(revision, changed);
    db.execute_batch("UPDATE statistics_operations_money_state SET projection_fingerprint=projection_fingerprint,updated_at=updated_at;").await.unwrap();
    assert_eq!(read(&db).await.1, changed);
    // Force the trigger's actual statement to fail after changing a shard.
    let old = fixture::scalar(
        &db,
        "SELECT mutation_revision AS value FROM statistics_projection_summary_shard WHERE shard_id=2",
    );
    db.execute_batch("UPDATE statistics_projection_summary_shard SET mutation_revision=9223372036854775807 WHERE shard_id=2;").await.unwrap();
    let overflow_before = fixture::observe::projection_digest(&db);
    assert!(db.execute_batch("UPDATE statistics_operations_money_state SET updated_at=updated_at+1 WHERE request_record_id=10002;").await.is_err());
    assert_eq!(fixture::observe::projection_digest(&db), overflow_before);
    db.execute_batch(format!(
        "UPDATE statistics_projection_summary_shard SET mutation_revision={old} WHERE shard_id=2;"
    ))
    .await
    .unwrap();
    assert_eq!(read(&db).await.1, changed);
    // PENDING timestamps count on operations pages; projection_status retains
    // its existing INGESTED/AWAITING-only time set.
    db.execute_batch(format!("UPDATE statistics_ingest_state SET status='PENDING',ingested_at={} WHERE request_record_id=10002 AND family='REQUEST';",fixture::NOW+100000)).await.unwrap();
    let operations = read(&db).await.0;
    let projection = StatisticsRepository::projection_status(&db).await.unwrap();
    assert_eq!(operations.data_updated_at, Some(fixture::NOW + 100000));
    assert!(projection.data_updated_at < operations.data_updated_at);
    assert_eq!(operations.pending_count, projection.pending_count);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_READ_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"revision","fingerprint_same_time":"different revision","no_op":"same revision","failed_statement":"full rollback","time_sets":"original distinct sets preserved","facts":"preserved","source_requests":16})
    );
    db.runtime().close_and_drain().await;
}
async fn extrema_and_plans(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    fixture::driver::drain(&db).await;
    let top = fixture::NOW + 100000;
    db.execute_batch(format!(
        "UPDATE statistics_ingest_state SET ingested_at={top} WHERE request_record_id=3001;"
    ))
    .await
    .unwrap();
    let hash = if sqlite {
        "zeroblob(32)"
    } else {
        "decode(repeat('00',32),'hex')"
    };
    db.execute_batch(format!("INSERT INTO statistics_operations_money_state(request_record_id,source_fingerprint,projection_fingerprint,usd_mask,updated_at) VALUES(3001,{hash},{hash},0,{top}) ON CONFLICT(request_record_id) DO UPDATE SET updated_at={top};")).await.unwrap();
    assert_eq!(read(&db).await.0.data_updated_at, Some(top));
    assert_eq!(
        fixture::scalar(
            &db,
            "SELECT COUNT(*) AS value FROM cost_fact WHERE request_record_id=3001"
        ),
        0
    );
    assert_eq!(
        fixture::scalar(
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
    let financial_before = finance(&db);
    db.execute_batch("DELETE FROM request_record WHERE record_id=3001;")
        .await
        .unwrap();
    assert_eq!(finance(&db), financial_before);
    let (after, revision) = read(&db).await;
    let expected = fixture::scalar(
        &db,
        "SELECT MAX(value) AS value FROM (SELECT MAX(ingested_at) AS value FROM statistics_ingest_state WHERE schema_epoch=3 UNION ALL SELECT MAX(updated_at) AS value FROM statistics_operations_money_state) extrema",
    );
    assert_eq!(after.data_updated_at, Some(expected));
    assert!(after.data_updated_at < Some(top));
    if !sqlite {
        db.execute_batch("ANALYZE statistics_ingest_state;ANALYZE statistics_operations_money_state;ANALYZE statistics_projection_summary_shard;ANALYZE request_record;ANALYZE statistics_operations_key;").await.unwrap();
        // Standard vacuum publishes visibility for the tiny freshly written
        // key table; do not change any planner setting to obtain this plan.
        db.execute_batch("VACUUM (ANALYZE) statistics_operations_key;")
            .await
            .unwrap();
    }
    let range = StatisticsRange {
        start_ms: fixture::NOW - 60000,
        end_ms: fixture::NOW + 60000,
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            OperationsSelection {
                view: OperationsView::Request,
                grouping: OperationsGrouping::Physical,
                filters: OperationsFilters::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            },
        )
        .unwrap(),
        page: StatisticsOperationsPage::default(),
        order: StatisticsOperationsOrder::Requests,
    };
    let plans = StatisticsRepository::operations_native_plans(&db, query)
        .await
        .unwrap()
        .into_iter()
        .filter(|p| matches!(p.statement.as_str(), "state" | "projection_status"))
        .collect::<Vec<_>>();
    assert_eq!(plans.len(), 2);
    for plan in &plans {
        assert!(!plan.sql.contains("SUM(") && !plan.sql.contains("COUNT("));
        let text = plan.lines.join("\n");
        assert!(
            text.contains("idx_statistics_ingest_state_epoch_"),
            "{text}"
        );
        if plan.statement == "state" {
            assert!(
                text.contains("idx_statistics_operations_money_state_updated"),
                "{text}"
            );
            assert!(text.contains("idx_request_record_received"), "{text}");
            assert!(text.contains("idx_operations_range"), "{text}");
        } else {
            // Projection status must not visit page-only money/coverage tables.
            assert!(
                !text.contains("statistics_operations_money_state"),
                "{text}"
            );
            assert!(!text.contains("request_record"), "{text}");
            assert!(!text.contains("statistics_operations_key"), "{text}");
        }
        if sqlite {
            assert!(
                !plan
                    .lines
                    .iter()
                    .any(|line| (line.contains("SCAN statistics_ingest_state")
                        || line.contains("SCAN statistics_operations_money_state"))
                        && !line.contains("USING COVERING INDEX")),
                "{text}"
            );
        } else {
            assert!(
                !text.contains("Seq Scan on statistics_ingest_state")
                    && !text.contains("Seq Scan on statistics_operations_money_state"),
                "{text}"
            );
        }
    }
    println!(
        "OPT_READ_SUMMARY {}",
        serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"case":"extrema_plans","source_requests":16,"remaining_requests":15,"cascade":"legacy V17 zero financial rows","maximum":"recomputed after deletion","status_rows":1,"validated_shards":16,"revision_bytes":revision.len(),"plans":plans.iter().map(|p|serde_json::json!({"statement":p.statement,"sql":p.sql,"lines":p.lines})).collect::<Vec<_>>()})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_summary_read_empty() {
    empty(true).await;
}
#[tokio::test]
async fn sqlite_summary_read_revision_and_time_sets() {
    revision(true).await;
}
#[tokio::test]
async fn sqlite_summary_read_extrema_and_plans() {
    extrema_and_plans(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary read"]
async fn postgres17_summary_read_empty() {
    empty(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary read"]
async fn postgres17_summary_read_revision_and_time_sets() {
    revision(false).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 summary read"]
async fn postgres17_summary_read_extrema_and_plans() {
    extrema_and_plans(false).await;
}

// Read through the production cached statements after corrupting only the
// rebuildable summary in an isolated fixture. Source/financial facts stay put.
async fn execute_summary_corruption(
    db: &TestDatabase,
    sqlite: bool,
    sql: impl Into<String>,
) -> cyder_database::DbResult<()> {
    let sql = sql.into();
    // The pragma is connection-local: bypass and restore CHECKs in the same
    // leased callback as each controlled mutation, never on a different lease.
    db.execute_batch(if sqlite {
        format!("PRAGMA ignore_check_constraints=ON;{sql}PRAGMA ignore_check_constraints=OFF;")
    } else {
        sql
    })
    .await
}
async fn status_rejects_corruption(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    fixture::driver::drain(&db).await;
    let original = StatisticsRepository::operations_state_probe(&db)
        .await
        .unwrap();
    let facts = fixture::observe::source_digest(&db);
    let columns = [
        "pending_count",
        "awaiting_usd_count",
        "ingested_count",
        "usd_mask_sum",
        "mutation_revision",
    ];
    if !sqlite {
        for column in columns.into_iter().chain(["shard_id"]) {
            execute_summary_corruption(&db, sqlite, format!("ALTER TABLE statistics_projection_summary_shard DROP CONSTRAINT statistics_projection_summary_shard_{column}_check;")).await.unwrap();
        }
    }
    for column in columns {
        let saved = fixture::scalar(
            &db,
            &format!(
                "SELECT {column} AS value FROM statistics_projection_summary_shard WHERE shard_id=0"
            ),
        );
        execute_summary_corruption(
            &db,
            sqlite,
            format!("UPDATE statistics_projection_summary_shard SET {column}=-1 WHERE shard_id=0;"),
        )
        .await
        .unwrap();
        assert!(
            StatisticsRepository::operations_state_probe(&db)
                .await
                .is_err(),
            "{column}"
        );
        assert!(
            StatisticsRepository::projection_status(&db).await.is_err(),
            "{column}"
        );
        execute_summary_corruption(
            &db,
            sqlite,
            format!(
                "UPDATE statistics_projection_summary_shard SET {column}={saved} WHERE shard_id=0;"
            ),
        )
        .await
        .unwrap();
        if sqlite {
            for invalid in ["1.5", "'invalid'", "X'3000626164'"] {
                execute_summary_corruption(&db, sqlite, format!("UPDATE statistics_projection_summary_shard SET {column}={invalid} WHERE shard_id=0;")).await.unwrap();
                assert!(
                    StatisticsRepository::operations_state_probe(&db)
                        .await
                        .is_err(),
                    "{column}/{invalid}"
                );
                assert!(
                    StatisticsRepository::projection_status(&db).await.is_err(),
                    "{column}/{invalid}"
                );
                execute_summary_corruption(&db, sqlite, format!("UPDATE statistics_projection_summary_shard SET {column}={saved} WHERE shard_id=0;")).await.unwrap();
            }
        }
        // NOT NULL remains enforced even while counter CHECKs are bypassed.
        assert!(
            execute_summary_corruption(
                &db,
                sqlite,
                format!(
                    "UPDATE statistics_projection_summary_shard SET {column}=NULL WHERE shard_id=0;"
                )
            )
            .await
            .is_err()
        );
        assert_eq!(
            StatisticsRepository::operations_state_probe(&db)
                .await
                .unwrap(),
            original
        );
        if column != "mutation_revision" {
            let other = fixture::scalar(
                &db,
                &format!(
                    "SELECT {column} AS value FROM statistics_projection_summary_shard WHERE shard_id=1"
                ),
            );
            execute_summary_corruption(&db, sqlite, format!("UPDATE statistics_projection_summary_shard SET {column}=1 WHERE shard_id=1;UPDATE statistics_projection_summary_shard SET {column}=9223372036854775807 WHERE shard_id=0;")).await.unwrap();
            assert!(
                StatisticsRepository::operations_state_probe(&db)
                    .await
                    .is_err(),
                "{column} overflow"
            );
            assert!(
                StatisticsRepository::projection_status(&db).await.is_err(),
                "{column} overflow"
            );
            execute_summary_corruption(&db, sqlite, format!("UPDATE statistics_projection_summary_shard SET {column}={saved} WHERE shard_id=0;UPDATE statistics_projection_summary_shard SET {column}={other} WHERE shard_id=1;")).await.unwrap();
        }
        assert_eq!(fixture::observe::source_digest(&db), facts);
        assert_eq!(
            StatisticsRepository::operations_state_probe(&db)
                .await
                .unwrap(),
            original
        );
    }
    let saved = ["shard_id", "pending_count", "awaiting_usd_count", "ingested_count", "usd_mask_sum", "mutation_revision"].map(|column| fixture::scalar(&db,&format!("SELECT {column} AS value FROM statistics_projection_summary_shard WHERE shard_id=15")));
    execute_summary_corruption(
        &db,
        sqlite,
        "DELETE FROM statistics_projection_summary_shard WHERE shard_id=15;",
    )
    .await
    .unwrap();
    assert!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .is_err()
    );
    assert!(StatisticsRepository::projection_status(&db).await.is_err());
    execute_summary_corruption(
        &db,
        sqlite,
        format!(
            "INSERT INTO statistics_projection_summary_shard VALUES({});",
            saved.map(|v| v.to_string()).join(",")
        ),
    )
    .await
    .unwrap();
    execute_summary_corruption(
        &db,
        sqlite,
        "INSERT INTO statistics_projection_summary_shard VALUES(16,0,0,0,0,0);",
    )
    .await
    .unwrap();
    assert!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .is_err()
    );
    assert!(StatisticsRepository::projection_status(&db).await.is_err());
    execute_summary_corruption(
        &db,
        sqlite,
        "DELETE FROM statistics_projection_summary_shard WHERE shard_id=16;",
    )
    .await
    .unwrap();
    assert_eq!(
        StatisticsRepository::operations_state_probe(&db)
            .await
            .unwrap(),
        original
    );
    assert_eq!(fixture::observe::source_digest(&db), facts);
    summary::audit(&db);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_summary_read_refuses_corruption_and_overflow() {
    status_rejects_corruption(true).await;
}
#[tokio::test]
#[ignore = "exact dedicated PostgreSQL17 status corruption fixture"]
async fn postgres17_summary_read_refuses_corruption_and_overflow() {
    status_rejects_corruption(false).await;
}
