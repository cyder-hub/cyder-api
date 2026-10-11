//! Submitted statement boundaries are observed separately from backend events.
use crate::{accumulator, fixture};
use cyder_database::{
    query_v2::QueryV2Repository,
    runtime::DatabaseMeasurement,
    statistics::{StatisticsBatchTestOptions, StatisticsRepository},
};
use std::time::Duration;
fn options() -> StatisticsBatchTestOptions {
    StatisticsBatchTestOptions {
        transaction_budget: Some(Duration::from_secs(20)),
        round_budget: Some(Duration::from_secs(60)),
        ..Default::default()
    }
}
async fn matches_single_sql(sqlite: bool) {
    for shape in [fixture::Shape::Dense, fixture::Shape::Sparse] {
        let (db, ids) = fixture::populate(fixture::fresh_database(sqlite).await, shape, 16).await;
        for id in ids.iter().copied().filter(|id| *id >= 10000) {
            QueryV2Repository::ensure_usd_projection(&db, id, fixture::NOW + 1)
                .await
                .unwrap();
        }
        fixture::driver::prepare_pending(&db, &ids).await;
        fixture::observe::install_probe(&db).await;
        let facts = fixture::observe::source_digest(&db);
        let measurement = DatabaseMeasurement::default();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        let before = fixture::observe::key_updates(&db);
        accumulator::drain(
            &db,
            ids.clone(),
            StatisticsBatchTestOptions {
                disable_collection: true,
                ..options()
            },
        )
        .await;
        let single = measurement.snapshot();
        db.runtime().set_test_measurement(None);
        let key_before = fixture::observe::key_updates(&db);
        let single_keys = (key_before.0 - before.0, key_before.1 - before.1);
        let expected = fixture::observe::existing_projection_digest(&db);
        let versions = fixture::observe::summary_revisions(&db).unwrap();
        crate::summary::audit(&db);
        fixture::verify::oracle(&db, &ids).await;
        accumulator::lifetime_oracle(&db, &ids).await;
        fixture::driver::prepare_pending(&db, &ids).await;
        let before = fixture::observe::key_updates(&db);
        measurement.reset();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        accumulator::drain(&db, ids.clone(), options()).await;
        let collected = measurement.snapshot();
        db.runtime().set_test_measurement(None);
        let after = fixture::observe::key_updates(&db);
        let collected_keys = (after.0 - before.0, after.1 - before.1);
        assert_eq!(collected_keys, single_keys, "internal updates differ");
        assert_eq!(collected_keys.1, 0);
        assert_eq!(fixture::observe::existing_projection_digest(&db), expected);
        crate::summary::audit(&db);
        let collected_versions = fixture::observe::summary_revisions(&db).unwrap();
        assert!(collected_versions.0 > versions.0 && collected_versions.1 > versions.1);
        assert_eq!(fixture::observe::source_digest(&db), facts);
        fixture::verify::oracle(&db, &ids).await;
        accumulator::lifetime_oracle(&db, &ids).await;
        assert!(collected.writes < single.writes);
        assert!(collected.dictionary_statements > 0);
        assert!(
            collected.collection_max_binds <= 900
                && collected.collection_max_rows <= 256
                && collected.collection_max_payload <= 256 * 1024
        );
        assert_eq!(collected.collection_oversize_singles, 0);
        assert_eq!(collected.query_errors, 0);
        // The original public per-marker path uses the same business cores;
        // compare its actual commits rather than inferring them from batches.
        fixture::driver::prepare_pending(&db, &ids).await;
        measurement.reset();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        fixture::driver::drain_per_marker_reference(&db).await;
        let per_marker = measurement.snapshot();
        db.runtime().set_test_measurement(None);
        assert!(per_marker.transaction_commits > collected.transaction_commits);
        assert!(per_marker.writes > collected.writes);
        assert_eq!(fixture::observe::existing_projection_digest(&db), expected);
        crate::summary::audit(&db);
        let per_marker_versions = fixture::observe::summary_revisions(&db).unwrap();
        assert!(
            per_marker_versions.0 > collected_versions.0
                && per_marker_versions.1 > collected_versions.1
        );
        assert_eq!(fixture::observe::source_digest(&db), facts);

        println!(
            "OPT_COLLECTION {}",
            serde_json::json!({"backend":if sqlite {"sqlite"}else{"postgres17"},"shape":shape,"source_requests":16,"single":single,"collected":collected,"per_marker":per_marker,"key_internal_updates":collected_keys.0,"key_internal_noops":collected_keys.1,"all_columns":"equal","oracle":"passed","lifetime_source_oracle":"passed","facts":"preserved"})
        );
        db.runtime().close_and_drain().await;
    }
}
async fn storage_boundaries(sqlite: bool) {
    let (db, _) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    let facts = fixture::observe::source_digest(&db);
    let measurement = DatabaseMeasurement::default();
    for case in ["rows", "binds", "payload", "duplicate", "too_many_binds"] {
        measurement.reset();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        let result = StatisticsRepository::test_collection_storage_boundary(&db, case).await;
        let observed = measurement.snapshot();
        db.runtime().set_test_measurement(None);
        if matches!(case, "duplicate" | "too_many_binds") {
            assert!(result.is_err());
            assert_eq!(observed.collection_statements, 0);
            assert_eq!(observed.transaction_rollbacks, 1);
        } else {
            result.unwrap();
            assert_eq!(observed.transaction_commits, 1);
        }
        assert!(observed.collection_max_rows <= 256 && observed.collection_max_binds <= 900);
        match case {
            "rows" => {
                assert_eq!(observed.collection_max_rows, 256);
                assert_eq!(observed.collection_statements, 2);
                assert_eq!(
                    fixture::scalar(
                        &db,
                        "SELECT COUNT(*) AS value FROM optimization_collection_rows"
                    ),
                    257
                );
            }
            "binds" => {
                assert_eq!(observed.collection_max_binds, 900);
                assert_eq!(observed.collection_statements, 2);
                assert_eq!(
                    fixture::scalar(
                        &db,
                        "SELECT SUM(amount_448) AS value FROM optimization_collection_binds"
                    ),
                    3
                );
            }
            "payload" => {
                assert_eq!(observed.collection_oversize_singles, 1);
                assert_eq!(observed.collection_max_rows, 1);
                assert_eq!(observed.collection_statements, 3);
                assert_eq!(
                    fixture::scalar(
                        &db,
                        "SELECT LENGTH(scope_label) AS value FROM optimization_collection_payload WHERE id=3"
                    ),
                    350000
                );
            }
            _ => {}
        }
        assert_eq!(fixture::observe::source_digest(&db), facts);
        println!(
            "OPT_COLLECTION {}",
            serde_json::json!({"backend":if sqlite {"sqlite"}else{"postgres17"},"case":case,"source_requests":16,"storage":"isolated test-owned shape","observed":observed,"facts":"preserved"})
        );
    }
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_collection_matches_single_sql_and_internal_work() {
    matches_single_sql(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_collection_matches_single_sql_and_internal_work() {
    matches_single_sql(false).await;
}
#[tokio::test]
async fn sqlite_collection_storage_boundaries() {
    storage_boundaries(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_collection_storage_boundaries() {
    storage_boundaries(false).await;
}
