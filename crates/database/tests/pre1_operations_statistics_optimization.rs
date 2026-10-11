//! Finite optimization contracts. No capacity test or implicit ignored sweep.
#[path = "fixtures/operations_statistics_optimization/mod.rs"]
mod fixture;
#[path = "fixtures/operations_statistics/mod.rs"]
mod source_fixture;

use cyder_database::{
    TestDatabase, runtime::DatabaseMeasurement, statistics::StatisticsRepository,
};

#[tokio::test]
async fn sqlite_measurement_observes_real_queries_and_transaction_completion() {
    let (database, id) = fixture::sqlite_source("measurement.sqlite").await;
    measurement_observes_real_queries_and_transaction_completion(database, id).await;
}

#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_measurement_observes_real_queries_and_transaction_completion() {
    let (database, id) = fixture::postgres_source().await;
    measurement_observes_real_queries_and_transaction_completion(database, id).await;
}

async fn measurement_observes_real_queries_and_transaction_completion(
    database: TestDatabase,
    id: i64,
) {
    let facts = fixture::facts(&database);
    let measurement = DatabaseMeasurement::default();
    database
        .runtime()
        .set_test_measurement(Some(measurement.clone()));
    StatisticsRepository::prepare_operations_projection(&database, id)
        .await
        .unwrap();
    let observed = measurement.snapshot();
    assert_eq!(observed.reads, 9);
    assert_eq!(observed.source_assemblies, 1);
    assert_eq!(observed.prepared_expansions, 0);
    assert_eq!(observed.transaction_begins, 1);
    assert_eq!(observed.transaction_commits, 1);
    assert_eq!(observed.transaction_rollbacks, 0);
    assert_eq!(observed.query_errors, 0);
    assert!(observed.queries >= observed.reads);
    measurement.reset();
    assert!(
        StatisticsRepository::prepare_operations_projection(&database, -1)
            .await
            .is_err()
    );
    let rejected = measurement.snapshot();
    assert_eq!(rejected.transaction_begins, 1);
    assert_eq!(rejected.transaction_rollbacks, 1);
    assert_eq!(rejected.transaction_commits, 0);
    assert_eq!(rejected.source_assemblies, 0);
    measurement.reset();
    StatisticsRepository::ingest_request_participation(&database, id, fixture::NOW)
        .await
        .unwrap();
    let observed = measurement.snapshot();
    assert_eq!(observed.transaction_commits, 1);
    assert_eq!(observed.source_assemblies, 1);
    assert_eq!(observed.prepared_expansions, 1);
    assert!(observed.writes > 0);
    assert!(observed.cache_preparations > 0);
    assert_eq!(fixture::facts(&database), facts);
    database.runtime().set_test_measurement(None);
    let before = measurement.snapshot().queries;
    StatisticsRepository::projection_status(&database)
        .await
        .unwrap();
    assert_eq!(measurement.snapshot().queries, before);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_measurement_is_isolated_between_concurrent_database_owners() {
    let ((left, left_id), (right, right_id)) = tokio::join!(
        fixture::sqlite_source("left.sqlite"),
        fixture::sqlite_source("right.sqlite")
    );
    let measurement = DatabaseMeasurement::default();
    left.runtime()
        .set_test_measurement(Some(measurement.clone()));
    let (left_result, right_result) = tokio::join!(
        StatisticsRepository::prepare_operations_projection(&left, left_id),
        StatisticsRepository::prepare_operations_projection(&right, right_id)
    );
    left_result.unwrap();
    right_result.unwrap();
    assert_eq!(measurement.snapshot().reads, 9);
    assert_eq!(measurement.snapshot().source_assemblies, 1);
    let left_runtime = left.runtime();
    let right_runtime = right.runtime();
    let (left_report, right_report) = tokio::join!(
        left_runtime.close_and_drain(),
        right_runtime.close_and_drain()
    );
    assert!(left_report.completed && right_report.completed);
}

#[tokio::test]
async fn sqlite_bounded_native_sources_have_dense_and_sparse_identities() {
    for shape in [fixture::Shape::Dense, fixture::Shape::Sparse] {
        let (database, ids) =
            fixture::populate(fixture::fresh_database(true).await, shape, 16).await;
        assert_eq!(ids.len(), 16);
        let native = ids
            .into_iter()
            .filter(|id| *id >= 10_000)
            .collect::<Vec<_>>();
        let sources = StatisticsRepository::prepare_operations_projection_batch(&database, native)
            .await
            .unwrap();
        let count = if shape == fixture::Shape::Dense { 1 } else { 2 };
        assert!(
            sources
                .iter()
                .all(|s| s.request.components().len() == count)
        );
        let models = sources
            .iter()
            .flat_map(|s| s.request.components())
            .map(|c| c.identity().model.as_ref().unwrap().id)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            models.len(),
            if shape == fixture::Shape::Dense {
                1
            } else {
                sources.len() * 2
            }
        );
        assert!(
            fixture::scalar(
                &database,
                "SELECT COUNT(*) AS value FROM cost_component WHERE billing_mode='FREE'"
            ) > 0
        );
        assert!(
            fixture::scalar(
                &database,
                "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
            ) > 0
        );
        database.runtime().close_and_drain().await;
    }
}

async fn cached_source_shapes_preserve_graphs(sqlite: bool) {
    let (database, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Sparse,
        48,
    )
    .await;
    let facts = fixture::observe::source_digest(&database);
    let measurement = DatabaseMeasurement::default();
    database
        .runtime()
        .set_test_measurement(Some(measurement.clone()));
    let mut expected = std::collections::BTreeMap::new();
    for id in &ids {
        expected.insert(
            *id,
            StatisticsRepository::prepare_operations_projection(&database, *id)
                .await
                .unwrap(),
        );
    }
    let single_cold = measurement.snapshot();
    assert_eq!(single_cold.reads, 48 * 9);
    assert!(single_cold.cache_preparations > 0 && single_cold.cache_preparations <= 5 * 9);
    measurement.reset();
    for id in ids.iter().rev() {
        assert_eq!(
            StatisticsRepository::prepare_operations_projection(&database, *id)
                .await
                .unwrap(),
            expected[id]
        );
    }
    let single_hot = measurement.snapshot();
    assert_eq!(single_hot.reads, 48 * 9);
    assert_eq!(single_hot.cache_preparations, 0);

    measurement.reset();
    // Warm each finite width across the entire five-connection pool. Mixing
    // widths, IDs and row types catches a shared-static-QueryId cache bug.
    for width in [1, 2, 4, 8, 16, 32] {
        for offset in 0..10 {
            let selected = ids
                .iter()
                .cycle()
                .skip(offset)
                .take(width)
                .copied()
                .collect::<Vec<_>>();
            let wanted = selected
                .iter()
                .map(|id| expected[id].clone())
                .collect::<Vec<_>>();
            assert_eq!(
                StatisticsRepository::prepare_operations_projection_batch(&database, selected)
                    .await
                    .unwrap(),
                wanted
            );
        }
    }
    let batch_cold = measurement.snapshot();
    assert_eq!(batch_cold.reads, 60 * 9);
    assert!(batch_cold.cache_preparations > 0 && batch_cold.cache_preparations <= 5 * 6 * 9);
    measurement.reset();
    for size in (1..=32).rev() {
        let mut selected = ids
            .iter()
            .cycle()
            .skip(size)
            .take(size)
            .copied()
            .collect::<Vec<_>>();
        selected.reverse();
        let wanted = selected
            .iter()
            .map(|id| expected[id].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            StatisticsRepository::prepare_operations_projection_batch(&database, selected)
                .await
                .unwrap(),
            wanted
        );
    }
    let batch_hot = measurement.snapshot();
    assert_eq!(batch_hot.reads, 32 * 9);
    assert_eq!(batch_hot.cache_preparations, 0);
    assert_eq!(batch_hot.source_assemblies, (1..=32).sum::<u64>());
    assert_eq!(batch_hot.writes, 0);
    assert_eq!(batch_hot.query_errors, 0);
    measurement.reset();
    for size in [33, 48] {
        let mut selected = ids[..size].to_vec();
        selected.reverse();
        let wanted = selected
            .iter()
            .map(|id| expected[id].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            StatisticsRepository::prepare_operations_projection_batch(&database, selected)
                .await
                .unwrap(),
            wanted
        );
    }
    let edge = measurement.snapshot();
    assert_eq!(edge.reads, 2 * 9);
    assert_eq!(
        edge.cache_preparations, 0,
        "larger edge shapes remain uncached"
    );
    assert_eq!(edge.writes, 0);
    database.runtime().set_test_measurement(None);
    assert_eq!(fixture::observe::source_digest(&database), facts);
    println!(
        "OPT_SOURCE_CACHE {}",
        serde_json::json!({
            "backend": if sqlite {"sqlite"} else {"postgres17"},
            "source_requests":48,"single_cold_prepares":single_cold.cache_preparations,
            "single_hot_prepares":single_hot.cache_preparations,
            "batch_cold_prepares":batch_cold.cache_preparations,
            "batch_hot_prepares":batch_hot.cache_preparations,
            "edge_uncached_prepares":edge.cache_preparations,"edge_reads":edge.reads,
            "batch_hot_reads":batch_hot.reads,"batch_hot_writes":batch_hot.writes,
            "cache_shapes_per_connection":63,"oracle":"same frozen graph as single loader",
            "facts":"preserved","internal_trigger_updates":0
        })
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_cached_source_shapes_preserve_graphs() {
    cached_source_shapes_preserve_graphs(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_cached_source_shapes_preserve_graphs() {
    cached_source_shapes_preserve_graphs(false).await;
}

async fn transaction_context_shares_sources_and_preserves_families(sqlite: bool) {
    use cyder_database::{query_v2::QueryV2Repository, statistics::StatisticsIngestOutcome};
    for shape in [fixture::Shape::Dense, fixture::Shape::Sparse] {
        let (database, ids) =
            fixture::populate(fixture::fresh_database(sqlite).await, shape, 16).await;
        fixture::driver::prepare_pending(&database, &ids).await;
        let id = 10_002;
        QueryV2Repository::ensure_usd_projection(&database, id, fixture::NOW + 1)
            .await
            .unwrap();
        let mut items = StatisticsRepository::pending_items(&database, 1500)
            .await
            .unwrap()
            .into_iter()
            .filter(|item| item.request_record_id == id)
            .collect::<Vec<_>>();
        items.sort_by_key(
            |item| match (item.family.as_str(), item.amount_kind.as_str()) {
                ("REQUEST", "NONE") => 0,
                ("USAGE", "NONE") => 1,
                ("MONEY", "VALUATION_SOURCE") => 2,
                ("MONEY", "WALLET_SOURCE") => 3,
                ("MONEY", "VALUATION_USD") => 4,
                ("MONEY", "WALLET_USD") => 5,
                _ => panic!("unexpected fixture family"),
            },
        );
        assert_eq!(items.len(), 6);
        let facts = fixture::observe::source_digest(&database);
        let measurement = DatabaseMeasurement::default();
        database
            .runtime()
            .set_test_measurement(Some(measurement.clone()));
        // prepare_pending projected SOURCE for 10001 before appending USD.
        // Calling that Existing family must still replace its MONEY snapshot.
        assert_eq!(
            fixture::scalar(
                &database,
                "SELECT usd_mask AS value FROM statistics_operations_money_state WHERE request_record_id=10001"
            ),
            0
        );
        let late = StatisticsRepository::ingest_money_source(
            &database,
            10001,
            cyder_database::statistics::StatisticsMoneyKind::Valuation,
            fixture::NOW + 2,
        )
        .await
        .unwrap();
        assert_eq!(late, StatisticsIngestOutcome::Existing);
        let late_refresh = measurement.snapshot();
        assert_eq!(late_refresh.source_assemblies, 1);
        assert_eq!(late_refresh.prepared_expansions, 1);
        assert_eq!(
            fixture::scalar(
                &database,
                "SELECT usd_mask AS value FROM statistics_operations_money_state WHERE request_record_id=10001"
            ),
            3
        );
        measurement.reset();
        let before = fixture::observe::projection_digest(&database);
        let mut invalid = items[0].clone();
        invalid.family = "INVALID".into();
        assert!(
            StatisticsRepository::test_ingest_request_transaction(
                &database,
                id,
                vec![items[0].clone(), invalid],
                fixture::NOW + 2
            )
            .await
            .is_err()
        );
        let rolled_back = measurement.snapshot();
        assert_eq!(rolled_back.transaction_begins, 1);
        assert_eq!(rolled_back.transaction_rollbacks, 1);
        assert_eq!(rolled_back.transaction_commits, 0);
        assert_eq!(fixture::observe::projection_digest(&database), before);

        measurement.reset();
        let outcomes = StatisticsRepository::test_ingest_request_transaction(
            &database,
            id,
            items.clone(),
            fixture::NOW + 2,
        )
        .await
        .unwrap();
        assert!(
            outcomes
                .iter()
                .all(|o| *o == StatisticsIngestOutcome::Inserted)
        );
        let shared = measurement.snapshot();
        assert_eq!(shared.transaction_begins, 1);
        assert_eq!(shared.transaction_commits, 1);
        assert_eq!(shared.source_assemblies, 1);
        assert_eq!(shared.prepared_expansions, 1);
        assert_eq!(shared.query_errors, 0);
        let after_first = fixture::observe::projection_digest(&database);
        measurement.reset();
        let replay = StatisticsRepository::test_ingest_request_transaction(
            &database,
            id,
            items,
            fixture::NOW + 2,
        )
        .await
        .unwrap();
        assert!(
            replay
                .iter()
                .all(|o| *o == StatisticsIngestOutcome::Existing)
        );
        let repeated = measurement.snapshot();
        assert_eq!(
            repeated.source_assemblies, 1,
            "MONEY still refreshes before Existing"
        );
        assert_eq!(
            repeated.prepared_expansions, 0,
            "unchanged money stays lazy"
        );
        assert_eq!(fixture::observe::projection_digest(&database), after_first);
        assert_eq!(fixture::observe::source_digest(&database), facts);
        database.runtime().set_test_measurement(None);

        // A normal specified-family call owns only that family.
        let untouched = 10_003;
        StatisticsRepository::ingest_request_participation(&database, untouched, fixture::NOW + 2)
            .await
            .unwrap();
        assert_eq!(
            fixture::scalar(
                &database,
                &format!(
                    "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id={untouched} AND family='USAGE' AND status='INGESTED'"
                )
            ),
            0
        );
        assert_eq!(
            fixture::scalar(
                &database,
                &format!(
                    "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id={untouched} AND family='MONEY' AND status='INGESTED'"
                )
            ),
            0
        );
        fixture::driver::drain(&database).await;
        fixture::verify::oracle(&database, &ids).await;
        assert_eq!(fixture::observe::source_digest(&database), facts);
        println!(
            "OPT_CONTEXT_SHARE {}",
            serde_json::json!({"backend": if sqlite {"sqlite"} else {"postgres17"}, "shape":shape,"source_requests":16,"families":6,"shared":shared,"replay":repeated,"late_existing_refresh":late_refresh,"rollback":"passed","oracle":"passed","facts":"preserved"})
        );
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite_transaction_context_shares_sources_and_preserves_families() {
    transaction_context_shares_sources_and_preserves_families(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_transaction_context_shares_sources_and_preserves_families() {
    transaction_context_shares_sources_and_preserves_families(false).await;
}

async fn key_updates_require_persistent_changes(sqlite: bool) {
    use cyder_database::statistics::OperationsKeyLabelInput;
    for initial_null in [false, true] {
        let (database, id) = if sqlite {
            fixture::sqlite_source("key-labels.sqlite").await
        } else {
            fixture::postgres_source().await
        };
        fixture::observe::install_probe(&database).await;
        let facts = fixture::observe::source_digest(&database);
        let initial = std::array::from_fn(|_| (!initial_null).then(|| "初始🚦".to_owned()));
        let partial = [
            Some("新用户🚦".into()),
            None,
            Some("新主模型".into()),
            None,
            None,
            None,
        ];
        let merged = [
            partial[0].clone(),
            initial[1].clone(),
            partial[2].clone(),
            initial[3].clone(),
            initial[4].clone(),
            initial[5].clone(),
        ];
        let old = std::array::from_fn(|_| Some("更早'标签".to_owned()));
        let steps = [
            (initial.clone(), 20, 20, 100, initial.clone(), 20, 20, false),
            (initial.clone(), 20, 20, 100, initial.clone(), 20, 20, false),
            (old.clone(), 20, 19, 100, initial.clone(), 20, 20, false),
            (partial, 20, 21, 100, merged.clone(), 20, 21, true),
            (old.clone(), 19, 99, 100, merged.clone(), 20, 21, false),
            (
                [None, None, None, None, None, None],
                21,
                22,
                100,
                merged.clone(),
                21,
                22,
                true,
            ),
            (old.clone(), 18, 3, 101, merged.clone(), 21, 22, true),
            (old.clone(), 21, 22, 101, merged.clone(), 21, 22, false),
            (old.clone(), 21, 22, 101, merged.clone(), 21, 22, false),
            (old, 18, 3, 100, merged, 21, 22, true),
        ];
        let mut key_count = 0;
        let mut changed_steps = 0;
        for (
            index,
            (
                labels,
                received_at,
                record_id,
                updated_at,
                expected,
                expected_time,
                expected_id,
                changed,
            ),
        ) in steps.into_iter().enumerate()
        {
            let before = fixture::observe::key_updates(&database);
            let keys = StatisticsRepository::test_write_operations_key_labels(
                &database,
                id,
                OperationsKeyLabelInput {
                    labels,
                    received_at,
                    record_id,
                    updated_at,
                },
            )
            .await
            .unwrap();
            if index == 0 {
                key_count = keys.len();
            }
            assert_eq!(keys.len(), key_count);
            assert!(key_count > 0);
            let after = fixture::observe::key_updates(&database);
            assert_eq!(
                after.0 - before.0,
                if changed { key_count as i64 } else { 0 }
            );
            assert_eq!(after.1, 0, "no unchanged key UPDATE reached either backend");
            if changed {
                changed_steps += 1;
            }
            let mut predicates = Vec::new();
            for (column, value) in [
                "user_name",
                "key_name",
                "primary_name",
                "provider_name",
                "logical_name",
                "single_name",
            ]
            .into_iter()
            .zip(expected)
            {
                predicates.push(match value {
                    Some(value) => format!(
                        "{column} IS NULL OR {column}<>'{}'",
                        value.replace('\'', "''")
                    ),
                    None => format!("{column} IS NOT NULL"),
                });
            }
            predicates.push(format!("label_received_at<>{expected_time} OR label_record_id<>{expected_id} OR updated_at<>{updated_at}"));
            assert_eq!(
                fixture::scalar(
                    &database,
                    &format!(
                        "SELECT COUNT(*) AS value FROM statistics_operations_key WHERE {}",
                        predicates.join(" OR ")
                    )
                ),
                0
            );
        }
        assert_eq!(changed_steps, 4);
        assert_eq!(
            fixture::observe::key_updates(&database),
            (4 * key_count as i64, 0)
        );
        assert_eq!(fixture::observe::source_digest(&database), facts);
        println!(
            "OPT_KEY_RULES {}",
            serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"initial_null":initial_null,"steps":10,"keys":key_count,"actual_updates":4*key_count,"unchanged_updates":0,"reducer":"equal to SQL in input order","facts":"preserved"})
        );
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite_key_updates_require_persistent_changes() {
    key_updates_require_persistent_changes(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_key_updates_require_persistent_changes() {
    key_updates_require_persistent_changes(false).await;
}

async fn bounded_driver_preserves_facts_and_oracle(sqlite: bool) {
    for shape in [fixture::Shape::Dense, fixture::Shape::Sparse] {
        let (database, ids) =
            fixture::populate(fixture::fresh_database(sqlite).await, shape, 16).await;
        let context = fixture::observe::context(&database);
        assert!(context["migrations"].as_u64().unwrap() >= 25);
        let _ = fixture::observe::summary_revisions(&database);
        fixture::driver::prepare_pending(&database, &ids).await;
        fixture::observe::install_probe(&database).await;
        let facts = fixture::observe::source_digest(&database);
        fixture::driver::drain(&database).await;
        assert!(
            StatisticsRepository::complete_rebuild_if_drained(&database, fixture::NOW + 3)
                .await
                .unwrap()
        );
        fixture::verify::oracle(&database, &ids).await;
        assert_eq!(fixture::observe::source_digest(&database), facts);
        let (updates, unchanged) = fixture::observe::key_updates(&database);
        assert!(updates >= 0);
        assert_eq!(
            unchanged, 0,
            "production family writers never update unchanged keys"
        );
        // Prove the probe counts a real no-change SQL UPDATE independently of
        // whether the optimized writer still performs such updates.
        database.execute_batch("UPDATE statistics_operations_key SET updated_at=updated_at WHERE row_key=(SELECT MIN(row_key) FROM statistics_operations_key)").await.unwrap();
        assert_eq!(
            fixture::observe::key_updates(&database),
            (updates + 1, unchanged + 1)
        );
        // Exercise a second checksum page, NULL, UTF-8 and escaped quotes in
        // a test-owned table; never mutate an Evidence or financial fact.
        database.execute_batch("CREATE TABLE checksum_fixture(row_id BIGINT PRIMARY KEY,label TEXT,amount BIGINT NOT NULL);INSERT INTO checksum_fixture(row_id,label,amount) WITH RECURSIVE n(value) AS (SELECT 1 UNION ALL SELECT value+1 FROM n WHERE value<515) SELECT value,CASE WHEN value%2=0 THEN NULL ELSE '冻结''名称' END,value*10 FROM n;").await.unwrap();
        let before = fixture::observe::source_digest(&database);
        database
            .execute_batch("UPDATE checksum_fixture SET amount=amount+1 WHERE row_id=515")
            .await
            .unwrap();
        assert_ne!(fixture::observe::source_digest(&database), before);
        database
            .execute_batch("UPDATE checksum_fixture SET amount=amount-1 WHERE row_id=515")
            .await
            .unwrap();
        assert_eq!(fixture::observe::source_digest(&database), before);
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite_bounded_driver_preserves_facts_and_oracle() {
    bounded_driver_preserves_facts_and_oracle(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_bounded_driver_preserves_facts_and_oracle() {
    bounded_driver_preserves_facts_and_oracle(false).await;
}

#[tokio::test]
#[ignore = "bounded baseline only: 32/256/1024 requests, warmup plus five samples"]
async fn bounded_baseline_sqlite() {
    fixture::benchmark::run(true).await;
}

#[tokio::test]
#[ignore = "bounded baseline only: dedicated PostgreSQL 17, 32/256/1024 requests"]
async fn bounded_baseline_postgres() {
    fixture::benchmark::run(false).await;
}

#[tokio::test]
#[ignore = "explicit short performance diagnosis; not formal acceptance evidence"]
async fn bounded_diagnostic_sqlite() {
    fixture::benchmark::diagnostic(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated PostgreSQL short diagnosis; not formal acceptance evidence"]
async fn bounded_diagnostic_postgres() {
    fixture::benchmark::diagnostic(false).await;
}

#[tokio::test]
#[ignore = "explicit five-sample Dense32 full-flow screening; not complete acceptance"]
async fn bounded_dense32_screening_sqlite() {
    fixture::benchmark::dense32_screening(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated PostgreSQL five-sample Dense32 screening; not complete acceptance"]
async fn bounded_dense32_screening_postgres() {
    fixture::benchmark::dense32_screening(false).await;
}

#[tokio::test]
#[ignore = "explicit five-sample Sparse32 regression screening; not complete acceptance"]
async fn bounded_regression_screening_sqlite() {
    fixture::benchmark::regression_screening(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated PG Dense32/plain and Dense256/key regression screening"]
async fn bounded_regression_screening_postgres() {
    fixture::benchmark::regression_screening(false).await;
}

#[tokio::test]
#[ignore = "explicit bounded terminal phase diagnosis; instrumentation changes timing"]
async fn bounded_terminal_phase_diagnostic_sqlite() {
    fixture::terminal_diagnostic(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated PostgreSQL terminal phase diagnosis; not formal acceptance"]
async fn bounded_terminal_phase_diagnostic_postgres() {
    fixture::terminal_diagnostic(false).await;
}

#[tokio::test]
#[ignore = "explicit instrumented Dense32 terminal diagnosis; not performance acceptance"]
async fn bounded_dense32_terminal_phase_diagnostic_sqlite() {
    fixture::terminal_dense32_diagnostic(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated PostgreSQL instrumented Dense32 terminal diagnosis"]
async fn bounded_dense32_terminal_phase_diagnostic_postgres() {
    fixture::terminal_dense32_diagnostic(false).await;
}

#[tokio::test]
#[ignore = "explicit native phase only: bounded original seed, one warmup and five measurements"]
async fn bounded_native_terminal_sqlite() {
    fixture::native_benchmark::run(true).await;
}

#[tokio::test]
#[ignore = "explicit dedicated PostgreSQL native phase only; no ingest acceptance"]
async fn bounded_native_terminal_postgres() {
    fixture::native_benchmark::run(false).await;
}

#[path = "fixtures/operations_statistics_optimization/batch.rs"]
mod batch;

#[path = "fixtures/operations_statistics_optimization/accumulator.rs"]
mod accumulator;

#[path = "fixtures/operations_statistics_optimization/money.rs"]
mod money;

#[path = "fixtures/operations_statistics_optimization/collection.rs"]
mod collection;

#[path = "fixtures/operations_statistics_optimization/dispatch.rs"]
mod dispatch;

#[path = "fixtures/operations_statistics_optimization/summary.rs"]
mod summary;

#[path = "fixtures/operations_statistics_optimization/read_summary.rs"]
mod read_summary;

#[path = "fixtures/operations_statistics_optimization/recovery_summary.rs"]
mod recovery_summary;

#[path = "fixtures/operations_statistics_optimization/activation.rs"]
mod activation;

#[path = "fixtures/operations_statistics_optimization/combination.rs"]
mod combination;

#[path = "fixtures/operations_statistics_optimization/status_diagnostic.rs"]
mod status_diagnostic;
#[tokio::test]
#[ignore = "explicit bounded state checkout/dispatch/SQL diagnosis; not acceptance"]
async fn bounded_status_execution_diagnostic_sqlite() {
    status_diagnostic::run(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated PG state checkout/dispatch/SQL diagnosis; not acceptance"]
async fn bounded_status_execution_diagnostic_postgres() {
    status_diagnostic::run(false).await;
}
