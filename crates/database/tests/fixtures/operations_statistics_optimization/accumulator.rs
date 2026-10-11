//! Same validated connection cores, merged versus sequential storage writes.
use crate::fixture;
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

async fn preflight_sizes_untouched_branches(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Sparse,
        48,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let native = ids
        .iter()
        .copied()
        .filter(|id| *id >= 10_000)
        .take(32)
        .collect::<Vec<_>>();
    assert_eq!(native.len(), 32);
    let facts = fixture::observe::source_digest(&db);
    let measurement = DatabaseMeasurement::default();
    db.runtime().set_test_measurement(Some(measurement.clone()));
    let result = StatisticsRepository::test_ingest_request_batch(
        &db,
        native.clone(),
        fixture::NOW + 2,
        options(),
    )
    .await
    .unwrap();
    let observed = measurement.snapshot();
    db.runtime().set_test_measurement(None);
    assert!(
        result.failed.is_empty() && result.deferred.is_empty() && result.stopped_with.is_none(),
        "{result:?}"
    );
    assert_eq!(result.committed.len(), native.len());
    assert!(result.attempts <= 2 * native.len() - 1);
    // One rejected parent and one fresh graph per committed request. The
    // sizing hint contains no source graph or contribution to reuse.
    assert_eq!(observed.transaction_rollbacks, 1);
    assert_eq!(observed.source_assemblies, 2 * native.len() as u64);
    assert_eq!(observed.prepared_expansions, native.len() as u64);
    assert_eq!(observed.query_errors, 0);
    for chunk in ids.chunks(32) {
        drain(&db, chunk.to_vec(), options()).await;
    }
    fixture::verify::oracle(&db, &ids).await;
    lifetime_oracle(&db, &ids).await;
    crate::summary::audit(&db);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_PREFLIGHT {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"source_requests":48,"batch_requests":32,"observed":observed,"oracle":"passed","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_preflight_sizes_untouched_branches_without_reusing_sources() {
    preflight_sizes_untouched_branches(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_preflight_sizes_untouched_branches_without_reusing_sources() {
    preflight_sizes_untouched_branches(false).await;
}
pub(super) async fn drain(
    db: &cyder_database::TestDatabase,
    mut ids: Vec<i64>,
    options: StatisticsBatchTestOptions,
) {
    for _ in 0..12 {
        let result = StatisticsRepository::test_ingest_request_batch(
            db,
            ids,
            fixture::NOW + 2,
            options.clone(),
        )
        .await
        .unwrap();
        assert!(
            result.failed.is_empty() && result.stopped_with.is_none(),
            "{result:?}"
        );
        ids = result.deferred;
        if ids.is_empty() {
            return;
        }
    }
    panic!("bounded contribution fixture did not drain");
}
pub(super) async fn lifetime_oracle(db: &cyder_database::TestDatabase, ids: &[i64]) {
    let totals = StatisticsRepository::lifetime(db).await.unwrap();
    assert_eq!(totals.request_count, ids.len() as i64);
    for (status, actual) in [
        ("SUCCESS", totals.success_count),
        ("ERROR", totals.error_count),
        ("CANCELLED", totals.cancelled_count),
    ] {
        assert_eq!(
            actual,
            fixture::scalar(
                db,
                &format!("SELECT COUNT(*) AS value FROM request_record WHERE status='{status}'")
            )
        );
    }
    let leaves = "FROM request_usage_quantity WHERE measure='TOKEN' AND modality='TEXT' AND purpose='STANDARD' AND observation_scope='COMPONENT' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') AND availability='KNOWN'";
    for (direction, cache, actual) in [
        ("INPUT", "UNCACHED", totals.uncached_input_sum),
        ("INPUT", "WRITE", totals.cache_write_input_sum),
        ("INPUT", "READ", totals.cache_read_input_sum),
        ("OUTPUT", "NOT_APPLICABLE", totals.output_sum),
    ] {
        assert_eq!(
            actual,
            fixture::scalar(
                db,
                &format!(
                    "SELECT COALESCE(SUM(quantity),0) AS value {leaves} AND direction='{direction}' AND cache_kind='{cache}'"
                )
            )
        );
    }
    let components = "SELECT request_record_id,component_ordinal,SUM(CASE WHEN cache_kind='UNCACHED' THEN quantity ELSE 0 END) AS uncached,SUM(CASE WHEN cache_kind='WRITE' THEN quantity ELSE 0 END) AS cache_write,SUM(CASE WHEN cache_kind='READ' THEN quantity ELSE 0 END) AS cache_read,SUM(CASE WHEN cache_kind='UNCACHED' THEN 1 ELSE 0 END) AS uc,SUM(CASE WHEN cache_kind='WRITE' THEN 1 ELSE 0 END) AS wc,SUM(CASE WHEN cache_kind='READ' THEN 1 ELSE 0 END) AS rc FROM request_usage_quantity WHERE measure='TOKEN' AND modality='TEXT' AND purpose='STANDARD' AND observation_scope='COMPONENT' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') AND availability='KNOWN' AND direction='INPUT' AND cache_kind IN ('UNCACHED','WRITE','READ') GROUP BY request_record_id,component_ordinal";
    for (aggregate, actual) in [
        ("COALESCE(SUM(cache_read),0)", totals.cache_ratio_read_sum),
        (
            "COALESCE(SUM(uncached+cache_write+cache_read),0)",
            totals.cache_ratio_input_sum,
        ),
        ("COUNT(*)", totals.cache_ratio_valid_count),
    ] {
        assert_eq!(
            actual,
            fixture::scalar(
                db,
                &format!(
                    "SELECT {aggregate} AS value FROM ({components}) valid_components WHERE uc=1 AND wc=1 AND rc=1"
                )
            )
        );
    }
}

async fn matches_sequential(sqlite: bool) {
    for shape in [fixture::Shape::Dense, fixture::Shape::Sparse] {
        let (db, mut ids) =
            fixture::populate(fixture::fresh_database(sqlite).await, shape, 16).await;
        // Append legitimate USD facts before either phase. Resetting only
        // rebuildable projections must not change preparation's late-USD state.
        for id in ids.iter().copied().filter(|id| *id >= 10000) {
            QueryV2Repository::ensure_usd_projection(&db, id, fixture::NOW + 1)
                .await
                .unwrap();
        }
        ids.reverse();
        fixture::driver::prepare_pending(&db, &fixture::ids(&db)).await;
        let facts = fixture::observe::source_digest(&db);
        let measurement = DatabaseMeasurement::default();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        drain(
            &db,
            ids.clone(),
            StatisticsBatchTestOptions {
                disable_accumulator: true,
                ..options()
            },
        )
        .await;
        let sequential = measurement.snapshot();
        // A second explicit rebuild must advance summary versions; compare
        // business projections and independently verify all summary counts.
        let expected = fixture::observe::existing_projection_digest(&db);
        let versions = fixture::observe::summary_revisions(&db).unwrap();
        crate::summary::audit(&db);
        fixture::verify::oracle(&db, &ids).await;
        lifetime_oracle(&db, &ids).await;
        db.runtime().set_test_measurement(None);
        fixture::driver::prepare_pending(&db, &fixture::ids(&db)).await;
        measurement.reset();
        db.runtime().set_test_measurement(Some(measurement.clone()));
        drain(&db, ids.clone(), options()).await;
        let merged = measurement.snapshot();
        assert_eq!(
            fixture::observe::existing_projection_digest(&db),
            expected,
            "all persisted columns differ from sequential writer"
        );
        crate::summary::audit(&db);
        let rebuilt_versions = fixture::observe::summary_revisions(&db).unwrap();
        assert!(rebuilt_versions.0 > versions.0 && rebuilt_versions.1 > versions.1);
        assert!(
            merged.writes < sequential.writes,
            "{shape:?}: merged {} sequential {}; merged={merged:?}; sequential={sequential:?}",
            merged.writes,
            sequential.writes
        );
        assert_eq!(merged.query_errors, 0);
        assert_eq!(fixture::observe::source_digest(&db), facts);
        db.runtime().set_test_measurement(None);
        fixture::verify::oracle(&db, &ids).await;
        lifetime_oracle(&db, &ids).await;
        println!(
            "OPT_ACCUMULATOR {}",
            serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"shape":shape,"source_requests":16,"sequential":sequential,"merged":merged,"all_projection_columns":"equal","lifetime_source_oracle":"passed","oracle":"passed","facts":"preserved"})
        );
        db.runtime().close_and_drain().await;
    }
}
async fn budget_checks_before_expansion(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    let facts = fixture::observe::source_digest(&db);
    let measurement = DatabaseMeasurement::default();
    db.runtime().set_test_measurement(Some(measurement.clone()));
    let selected = vec![10002, 10003, 10004, 10005];
    // A multi-request budget below one graph rejects before expansion. Singles
    // retain the full production bound, so legitimate input still completes.
    let report = StatisticsRepository::test_ingest_request_batch(
        &db,
        selected,
        fixture::NOW + 2,
        StatisticsBatchTestOptions {
            expanded_row_budget: Some(0),
            ..options()
        },
    )
    .await
    .unwrap();
    assert_eq!(report.attempts, 7);
    assert_eq!(report.committed_sub_batches, 4);
    assert_eq!(report.committed.len(), 4);
    assert!(report.failed.is_empty() && report.deferred.is_empty());
    let metrics = measurement.snapshot();
    assert_eq!(metrics.transaction_rollbacks, 3);
    assert_eq!(metrics.transaction_commits, 4);
    assert_eq!(
        metrics.prepared_expansions, 4,
        "failed multi-request transactions must not expand any graph"
    );
    db.runtime().set_test_measurement(None);
    fixture::driver::drain(&db).await;
    fixture::verify::oracle(&db, &ids).await;
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_ACCUMULATOR {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"source_requests":16,"budget_before_expansion":metrics,"attempts":report.attempts,"legal_single_fallback":"passed","oracle":"passed","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_accumulator_matches_sequential() {
    matches_sequential(true).await;
}
#[tokio::test]
async fn sqlite_accumulator_budget_checks_before_expansion() {
    budget_checks_before_expansion(true).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_accumulator_matches_sequential() {
    matches_sequential(false).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_accumulator_budget_checks_before_expansion() {
    budget_checks_before_expansion(false).await;
}

async fn label_candidates_match_sequential_sql(sqlite: bool) {
    use cyder_database::statistics::OperationsKeyLabelInput;
    for initial_null in [false, true] {
        for baseline in [(15, 99), (25, 25)] {
            let (db, id) = if sqlite {
                fixture::sqlite_source("accumulator-labels.sqlite").await
            } else {
                fixture::postgres_source().await
            };
            let facts = fixture::observe::source_digest(&db);
            StatisticsRepository::test_write_operations_key_labels(
                &db,
                id,
                OperationsKeyLabelInput {
                    labels: std::array::from_fn(|_| (!initial_null).then(|| "已有🚦'".into())),
                    received_at: baseline.0,
                    record_id: baseline.1,
                    updated_at: 100,
                },
            )
            .await
            .unwrap();
            let entries = [
                (std::array::from_fn(|_| Some("太早".into())), 10, 50, 100),
                (
                    [
                        Some("新用户🚦'".into()),
                        None,
                        Some("模型".into()),
                        None,
                        None,
                        None,
                    ],
                    20,
                    21,
                    100,
                ),
                ([None, None, None, None, None, None], 21, 22, 100),
                (
                    std::array::from_fn(|_| Some("逆序忽略".into())),
                    19,
                    99,
                    100,
                ),
                (
                    std::array::from_fn(|_| Some("相同stamp忽略".into())),
                    21,
                    22,
                    100,
                ),
                (
                    [None, None, None, None, None, Some("末组件".into())],
                    22,
                    23,
                    89,
                ),
            ];
            let keys = StatisticsRepository::test_accumulator_key_label_sequence(
                &db,
                id,
                entries
                    .into_iter()
                    .map(
                        |(labels, received_at, record_id, updated_at)| OperationsKeyLabelInput {
                            labels,
                            received_at,
                            record_id,
                            updated_at,
                        },
                    )
                    .collect(),
            )
            .await
            .unwrap();
            assert!(!keys.is_empty());
            assert_eq!(fixture::observe::source_digest(&db), facts);
            println!(
                "OPT_ACCUMULATOR {}",
                serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"label_candidates":"equal to sequential SQL","initial_null":initial_null,"persisted_watermark":baseline,"steps":6,"keys":keys.len(),"facts":"preserved"})
            );
            db.runtime().close_and_drain().await;
        }
    }
}
#[tokio::test]
async fn sqlite_accumulator_label_candidates_match_sequential_sql() {
    label_candidates_match_sequential_sql(true).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL 17"]
async fn postgres17_accumulator_label_candidates_match_sequential_sql() {
    label_candidates_match_sequential_sql(false).await;
}
