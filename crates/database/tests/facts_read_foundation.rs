//! Bounded retained-fact reads, independent from all stored statistics rows.
#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase, catalog_v2::CatalogV2Repository, runtime::observation::*,
    source27_statistics::facts::*, terminal_v20::TerminalStoreV20,
};
use cyder_domain::statistics::{StatisticsRange, operations::*};
use fixture::baseline::accounting::snapshot::rows;
use std::sync::{Arc, Mutex};

const PG_NAME: &str = "cyder_facts_read_foundation_test";
const DERIVED: &[&str] = &[
    "metric_request_rollup_minute",
    "metric_usage_rollup_minute",
    "metric_http_status_rollup_minute",
    "metric_ingested_request_record",
    "cost_analysis_component_projection",
    "cost_analysis_request_projection",
    "cost_analysis_projection_state",
    "statistics_request_minute",
    "statistics_request_day",
    "statistics_usage_minute",
    "statistics_usage_day",
    "statistics_money_minute",
    "statistics_money_day",
    "statistics_self_minute",
    "statistics_self_day",
    "statistics_lifetime",
    "statistics_operations_request",
    "statistics_operations_usage",
    "statistics_operations_quantity",
    "statistics_operations_quality",
    "statistics_operations_histogram",
    "statistics_operations_money",
    "statistics_operations_money_state",
    "statistics_operations_key",
    "statistics_ingest_state",
    "statistics_rebuild_state",
    "cost_usd_backfill_run",
];
fn selection(view: OperationsView) -> OperationsSelection {
    OperationsSelection {
        view,
        grouping: OperationsGrouping::Physical,
        filters: OperationsFilters::default(),
        money_metric: OperationsMoneyMetric::Valuation,
    }
}
#[derive(Default)]
struct Capture(Mutex<Vec<DatabaseOperationObservation>>);
impl DatabaseObservationSink for Capture {
    fn completed(&self, event: DatabaseOperationObservation) {
        self.0.lock().unwrap().push(event);
    }
}

async fn read(db: &TestDatabase, plan: FactReadPlan) -> FactTotals {
    let selection = plan.selection;
    StatisticsFacts::fold(
        db,
        plan,
        FactTotals::empty(selection.view),
        move |result, source| {
            let cell = source.contribution(selection)?.total;
            result.merge(&FactTotals::from_cell(&cell, &source, selection))
        },
    )
    .await
    .unwrap()
}
async fn matrix(db: &TestDatabase) {
    let (_, sources) = fixture::install_21(db).await;
    fixture::start(db).unwrap();
    db.refresh_statistics_schema_boundary();
    let before = fixture::login::source_graph(db);
    for table in DERIVED {
        assert!(
            !before.contains_key(*table),
            "retired table remains: {table}"
        );
    }
    let cleared = before.clone();
    let view = OperationsView::Request;
    let plan = FactReadPlan::lifetime(selection(view)).unwrap();
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&db.runtime(), uuid::Uuid::new_v4(), capture.clone());
    let large = scope.run(read(db, plan.clone())).await;
    assert_eq!(large.totals.requests.total().unwrap(), 7);
    let large_sql = scope.snapshot().sql_count;
    assert_eq!(scope.snapshot().transaction_begins, 1);
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&db.runtime(), uuid::Uuid::new_v4(), capture.clone());
    let small = scope
        .run(read(db, plan.clone().test_pages(2, None).unwrap()))
        .await;
    assert_eq!(
        small, large,
        "different bounded pages cannot change exact totals"
    );
    assert_eq!(
        scope.snapshot().sql_count,
        large_sql + 30,
        "one ID plus nine child queries per page, never N+1"
    );
    assert_eq!(
        capture.0.lock().unwrap().len(),
        1,
        "one connection/transaction owner"
    );
    let components = read(
        db,
        FactReadPlan::lifetime(selection(OperationsView::Component)).unwrap(),
    )
    .await;
    assert_eq!(components.totals.requests.total().unwrap(), 6);
    assert_eq!(components.totals.component_count, 7);
    assert!(components.wallet_usd.is_none());
    let owner = rows(
        db,
        "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=50",
    )[0]
    .parse::<i64>()
    .unwrap();
    let personal = read(db, plan.clone().for_user(owner).unwrap()).await;
    assert_eq!(personal.totals.requests.total().unwrap(), 6);
    let other = rows(
        db,
        "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=60",
    )[0]
    .parse::<i64>()
    .unwrap();
    assert_ne!(other, owner);
    assert_eq!(
        read(db, plan.clone().for_user(other).unwrap())
            .await
            .totals
            .requests
            .total()
            .unwrap(),
        1
    );
    assert!(
        plan.clone()
            .for_user(owner)
            .unwrap()
            .for_user(other)
            .is_err()
    );
    let ranges = FactReadPlan::ranges(
        selection(view),
        vec![
            StatisticsRange {
                start_ms: 0,
                end_ms: 11,
            },
            StatisticsRange {
                start_ms: 1_790_128_799_000,
                end_ms: 1_790_137_000_000,
            },
        ],
    )
    .unwrap();
    assert_eq!(
        read(db, ranges).await,
        large,
        "two periods share the same snapshot and retain each parent once"
    );
    // Frozen identity labels survive mutable catalog renames and deletion.
    db.execute_batch("UPDATE model SET current_public_name='new mutable name' WHERE id=10")
        .await
        .unwrap();
    let names = StatisticsFacts::fold(db, plan.clone(), Vec::new(), |names, source| {
        if source.request.dimensions().request_record_id == 1003 {
            names.extend(
                source
                    .request
                    .components()
                    .iter()
                    .filter_map(|c| c.identity().model.as_ref())
                    .map(|m| m.name.clone()),
            );
        }
        Ok(())
    })
    .await
    .unwrap();
    assert!(
        names
            .iter()
            .any(|name| name.as_deref() == Some("retained-model"))
    );
    assert!(
        !names
            .iter()
            .any(|name| name.as_deref() == Some("new mutable name"))
    );

    // A real native writer commits between the first and subsequent pages.
    // Both current and previous consumers will fold this one read snapshot.
    let barrier = FactReadBarrier::default();
    let snapshot_plan = plan
        .clone()
        .for_user(owner)
        .unwrap()
        .test_pages(2, Some(barrier.clone()))
        .unwrap();
    let runtime = db.runtime();
    let pending = tokio::spawn(async move {
        let selection = snapshot_plan.selection;
        StatisticsFacts::fold(
            &runtime,
            snapshot_plan,
            FactTotals::empty(view),
            move |result, source| {
                result.merge(&FactTotals::from_cell(
                    &source.contribution(selection)?.total,
                    &source,
                    selection,
                ))
            },
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    let profile = cyder_database::catalog_v2::accounting_historical::SourceAccountingRepository::get_accounting_profile(db, 42)
        .await
        .unwrap();
    let source = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let input = fixture::native(fixture::transition::v19::input(source, &profile, 4500), db);
    TerminalStoreV20::persist(db, input).await.unwrap();
    barrier.release();
    assert_eq!(
        pending.await.unwrap().totals.requests.total().unwrap(),
        6,
        "a later page cannot see a concurrent commit"
    );
    assert_eq!(
        read(db, plan.for_user(owner).unwrap())
            .await
            .totals
            .requests
            .total()
            .unwrap(),
        7,
        "next explicit query reads the new fact"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_fact_read_is_bounded_exact_owned_and_snapshot_consistent() {
    matrix(&TestDatabase::new_sqlite_source16_default("facts-read-foundation.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires named loopback PG17 cyder_facts_read_foundation_test"]
async fn postgres17_fact_read_is_bounded_exact_owned_and_snapshot_consistent() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_NAME, "postgres");
    matrix(&TestDatabase::new_postgres_source16(&url).await).await;
}
