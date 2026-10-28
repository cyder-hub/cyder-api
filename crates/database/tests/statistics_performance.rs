//! Opt-in Current30 measurements, bounded at 50k native requests. No production DB.
use cyder_database::{
    TestDatabase,
    runtime::{
        DatabaseMeasurement, DatabaseRuntime,
        observation::{
            DatabaseObservationScope, DatabaseObservationSink, DatabaseObservationSnapshot,
            DatabaseOperationObservation,
        },
        query_read::QueryReadScope,
    },
    statistics::{
        StatisticsBucketRange, StatisticsOperationsOrder, StatisticsOperationsPage,
        StatisticsOperationsQuery, StatisticsRepository, StatisticsSelfCurrentQuery,
        StatisticsSelfModelsQuery, StatisticsSelfPage, StatisticsSelfRangeQuery,
    },
    terminal_v23::{TerminalRequestInputV23, TerminalStoreV23},
    test_support::{phase2_source28_postgres as pg, phase3_terminal as fixture},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
    },
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

struct Sink;
impl DatabaseObservationSink for Sink {
    fn completed(&self, _: DatabaseOperationObservation) {}
}

async fn scoped_read(
    runtime: &DatabaseRuntime,
    operation: &str,
    rows: i64,
) -> DatabaseObservationSnapshot {
    let observation =
        DatabaseObservationScope::new(runtime, uuid::Uuid::new_v4(), std::sync::Arc::new(Sink));
    let budget = QueryReadScope::new(runtime, Duration::from_secs(300)).unwrap();
    observation
        .run(budget.scope(read(runtime, operation, rows)))
        .await;
    observation.finish_caller()
}

fn personal() -> StatisticsSelfCurrentQuery {
    StatisticsSelfCurrentQuery {
        scope: StatisticsSelfRangeQuery {
            user_id: 7,
            range: StatisticsRange {
                start_ms: 1000,
                end_ms: 2000,
            },
            filters: Default::default(),
        },
        buckets: (0..20)
            .map(|i| StatisticsBucketRange {
                start_ms: 1000 + i * 50,
                end_ms: 1050 + i * 50,
            })
            .collect(),
    }
}

fn management(details: bool) -> StatisticsOperationsQuery {
    StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            StatisticsRange {
                start_ms: 1000,
                end_ms: 2000,
            },
            StatisticsTimezone::parse("UTC").unwrap(),
            2000,
            OperationsSelection {
                view: OperationsView::Request,
                grouping: OperationsGrouping::Physical,
                money_metric: OperationsMoneyMetric::Valuation,
                filters: OperationsFilters::default(),
            },
        )
        .unwrap(),
        page: StatisticsOperationsPage {
            limit: 5,
            offset: 0,
        },
        order: StatisticsOperationsOrder::Requests,
        include_usage_details: details,
    }
}

async fn read(runtime: &DatabaseRuntime, operation: &str, rows: i64) {
    let q = personal();
    match operation {
        "today" => {
            let result = StatisticsRepository::personal_facts_today(runtime, 7, q.scope.range)
                .await
                .unwrap();
            assert_eq!(result.requests.total().unwrap(), (rows - rows / 4) as u64);
        }
        "lifetime" => {
            let result = StatisticsRepository::personal_facts_lifetime(runtime, 7, 2000)
                .await
                .unwrap();
            assert_eq!(result.requests.total().unwrap(), rows as u64);
        }
        "current" => {
            let result = StatisticsRepository::personal_facts_current(runtime, q)
                .await
                .unwrap();
            assert_eq!(
                result.totals.requests.total_count().unwrap(),
                (rows - rows / 4) as u64
            );
        }
        "previous" => {
            let result = StatisticsRepository::personal_facts_previous(
                runtime,
                StatisticsSelfRangeQuery {
                    range: StatisticsRange {
                        start_ms: 0,
                        end_ms: 1000,
                    },
                    ..q.scope
                },
            )
            .await
            .unwrap();
            assert_eq!(result.requests.total().unwrap(), (rows / 4) as u64);
        }
        "models" => {
            let result = StatisticsRepository::personal_facts_models(
                runtime,
                StatisticsSelfModelsQuery {
                    scope: q.scope,
                    grouping: Default::default(),
                    order: Default::default(),
                    page: StatisticsSelfPage::default(),
                },
            )
            .await
            .unwrap();
            assert_eq!(result.models.items.len(), 1);
            assert_eq!(
                result.models.items[0]
                    .totals
                    .requests
                    .total_count()
                    .unwrap(),
                (rows - rows / 4) as u64
            );
        }
        "management" | "management_details" => {
            let result = StatisticsRepository::operations_facts_snapshot(
                runtime,
                management(operation == "management_details"),
            )
            .await
            .unwrap();
            assert_eq!(result.lifetime.request_count, rows as u64);
            assert_eq!(
                result
                    .previous
                    .as_ref()
                    .unwrap()
                    .totals
                    .totals
                    .requests
                    .total()
                    .unwrap(),
                (rows / 4) as u64
            );
            assert_eq!(
                result.current.totals.totals.requests.total().unwrap(),
                (rows - rows / 4) as u64
            );
            assert_eq!(result.models.items.len(), 1);
        }
        _ => panic!("closed benchmark operation"),
    }
}

fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}

async fn measured(runtime: &DatabaseRuntime, operation: &str, rows: i64, parallel: bool) -> Value {
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let rss_before = rss_kib();
    let started = Instant::now();
    let observations = if parallel {
        let (first, second) = tokio::join!(
            scoped_read(runtime, operation, rows),
            scoped_read(runtime, operation, rows)
        );
        vec![first, second]
    } else {
        vec![scoped_read(runtime, operation, rows).await]
    };
    let elapsed = started.elapsed().as_micros();
    runtime.set_test_measurement(None);
    json!({"rows": rows, "operation": operation, "parallel": parallel,
        "duration_us": elapsed, "rss_before_kib": rss_before, "rss_after_kib": rss_kib(),
        "database": measurement.snapshot(), "observations": observations})
}

async fn batch_measurements(runtime: &DatabaseRuntime, rows: i64) -> Vec<Value> {
    use cyder_database::statistics::facts::{FactReadPlan, StatisticsFacts};
    let mut results = Vec::new();
    for usage in [false, true] {
        for size in [128, 256, 512] {
            let plan = FactReadPlan::ranges(
                management(false).plan.selection,
                vec![StatisticsRange {
                    start_ms: 0,
                    end_ms: 2000,
                }],
            )
            .unwrap();
            let plan = if usage { plan.with_usage() } else { plan };
            let plan = plan.test_pages(size, None).unwrap();
            for sample in 0..3 {
                let measurement = DatabaseMeasurement::default();
                runtime.set_test_measurement(Some(measurement.clone()));
                let budget = QueryReadScope::new(runtime, Duration::from_secs(300)).unwrap();
                let observation = DatabaseObservationScope::new(
                    runtime,
                    uuid::Uuid::new_v4(),
                    std::sync::Arc::new(Sink),
                );
                let started = Instant::now();
                let count = observation
                    .run(budget.scope(StatisticsFacts::fold(
                        runtime,
                        plan.clone(),
                        0_u64,
                        |count, _| {
                            *count += 1;
                            Ok(())
                        },
                    )))
                    .await
                    .unwrap();
                let elapsed = started.elapsed().as_micros();
                assert_eq!(count, rows as u64);
                runtime.set_test_measurement(None);
                results.push(json!({"rows":rows,"operation":if usage {"batch_billing"} else {"batch_ordinary"},
                    "batch_size":size,"sample":sample,"duration_us":elapsed,"parallel":false,
                    "database":measurement.snapshot(),"observations":[observation.finish_caller()]}));
            }
        }
    }
    results
}

fn seed_input(n: i64, templates: &[TerminalRequestInputV23]) -> TerminalRequestInputV23 {
    let template = &templates[(n % 100) as usize];
    let mut graph = template.terminal().input().clone();
    graph.artifacts.clear();
    let id = cyder_domain::request_evidence::v22::FactIdV22::try_new(100_000 + n).unwrap();
    graph.record.record_id = id;
    graph.data.request_record_id = id;
    graph.record.request_id = cyder_domain::request_evidence::RequestRecordId::parse(
        &uuid::Uuid::from_u128((100_000 + n) as u128).to_string(),
    )
    .unwrap();
    let at = if n % 4 == 0 { 100 } else { 1100 + n % 800 };
    graph.record.received_at = at;
    graph.record.persisted_at = at + 10;
    graph.data.detail_json.upstream_request_sent_at = Some(at);
    TerminalRequestInputV23::new(
        cyder_domain::request_evidence::v23::TerminalRecordV23::try_new(graph).unwrap(),
        template.usage().clone(),
        template.pricing().cloned().map(Box::new),
        None,
    )
}

async fn benchmark(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    // Reuse the 100 fixed usage variants while every request is still validated
    // and committed by Store. Sample equality guards the original seed dataset.
    let templates = (0..100)
        .map(|n| fixture::input_with_output(100_000 + n, AccountingMode::CostOnly, None, n as u64))
        .collect::<Vec<_>>();
    let mut results = Vec::new();
    let runtime = db.runtime();
    let mut previous = 0;
    // No million-row workload: the largest explicit fixture is 50k.
    for rows in [1000, 10_000, 30_000, 50_000] {
        for n in previous + 1..=rows {
            let value = seed_input(n, &templates);
            if n <= 100 || n % 1000 == 0 {
                let original = fixture::input_with_output(
                    100_000 + n,
                    AccountingMode::CostOnly,
                    None,
                    (n % 100) as u64,
                );
                let mut graph = original.terminal().input().clone();
                graph.artifacts.clear();
                graph.record.received_at = value.terminal().input().record.received_at;
                graph.record.persisted_at = graph.record.received_at + 10;
                graph.data.detail_json.upstream_request_sent_at = Some(graph.record.received_at);
                let original = fixture::rated_input(
                    graph,
                    original.usage().clone(),
                    original.pricing().cloned(),
                );
                assert_eq!(
                    serde_json::to_value(value.terminal().input()).unwrap(),
                    serde_json::to_value(original.terminal().input()).unwrap()
                );
            }
            TerminalStoreV23::persist(&db, value).await.unwrap();
        }
        previous = rows;
        println!("statistics benchmark seeded {rows}");
        if db.database_url().starts_with("postgres") {
            db.execute_batch("ANALYZE").await.unwrap();
        }
        for operation in [
            "today",
            "lifetime",
            "current",
            "previous",
            "models",
            "management",
            "management_details",
        ] {
            // First read is separate; three repeats are samples, never labelled P95.
            for sample in 0..4 {
                let mut result = measured(&runtime, operation, rows, false).await;
                result["sample"] = json!(sample);
                result["first_read"] = json!(sample == 0);
                println!("STATISTICS_MEASUREMENT {result}");
                results.push(result);
            }
            let result = measured(&runtime, operation, rows, true).await;
            println!("STATISTICS_MEASUREMENT {result}");
            results.push(result);
        }
        if rows == 30_000 {
            results.extend(batch_measurements(&runtime, rows).await);
        }
        if let Ok(path) = std::env::var("CYDER_TEST_STATISTICS_REPORT") {
            std::fs::write(
                path,
                serde_json::to_vec_pretty(&json!({
                    "backend": format!("{:?}", runtime.backend()), "measurements": results,
                }))
                .unwrap(),
            )
            .unwrap();
        }
    }
    assert!(runtime.close_and_drain().await.completed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bounded 1k/10k/30k/50k release measurement; explicit opt-in"]
async fn sqlite_bounded_statistics_measurement() {
    benchmark(TestDatabase::new_sqlite_default("statistics-performance.sqlite").await).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the owned PostgreSQL17 fixture and explicit measurement opt-in"]
async fn postgres17_bounded_statistics_measurement() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    benchmark(TestDatabase::new_postgres(&url).await).await;
}
