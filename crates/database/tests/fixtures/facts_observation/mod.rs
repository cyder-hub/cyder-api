//! Finite measurements over the exact task-1 fixture. This is not a capacity gate.
use super::{REMOVED, fixture};
use cyder_database::{TestDatabase, runtime::observation::*, source27_statistics::*};
use cyder_domain::statistics::{
    StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};
use uuid::Uuid;

pub(super) type Graph = BTreeMap<String, (Vec<String>, Vec<String>)>;

#[derive(Default)]
pub struct Capture(pub Mutex<Vec<DatabaseOperationObservation>>);
impl DatabaseObservationSink for Capture {
    fn completed(&self, event: DatabaseOperationObservation) {
        self.0.lock().unwrap().push(event);
    }
}

pub fn enabled() -> bool {
    std::env::var_os("CYDER_FACTS_OBSERVATION_OUTPUT").is_some()
}

fn process_memory() -> Value {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return Value::Null;
    };
    let mut fields = BTreeMap::new();
    for line in status.lines() {
        if let Some((name, value)) = line.split_once(':')
            && ["VmRSS", "VmHWM"].contains(&name)
            && let Some(kib) = value
                .split_whitespace()
                .next()
                .and_then(|text| text.parse::<u64>().ok())
        {
            fields.insert(name, kib);
        }
    }
    json!(fields)
}

pub fn retained(graph: Graph) -> Graph {
    graph
        .into_iter()
        .filter(|(name, _)| !REMOVED.contains(&name.as_str()))
        .collect()
}

pub fn writer_delta(before: &Graph, after: &Graph) -> Value {
    let mut result = BTreeMap::new();
    for (name, (_, rows)) in before {
        let after_rows = &after[name].1;
        if rows != after_rows {
            result.insert(
                name,
                json!({"before_rows":rows.len(), "after_rows":after_rows.len(),
                "net_rows_added":after_rows.len() as i64 - rows.len() as i64,
                "retained_values_changed":true}),
            );
        }
    }
    json!(result)
}

pub async fn measure_reads(
    database: &TestDatabase,
    sources: &[cyder_database::source27_statistics::facts::FactSnapshot],
    terminal: Value,
) {
    let facts = retained(fixture::login::source_graph(database));
    let first = sources
        .iter()
        .map(|source| source.request.dimensions().received_at)
        .min()
        .unwrap();
    let last = sources
        .iter()
        .map(|source| source.request.dimensions().received_at)
        .max()
        .unwrap();
    // The frozen fixture deliberately contains historical and current facts.
    // Query each finite time cluster within the existing public span limit.
    let recent_start = sources
        .iter()
        .map(|source| source.request.dimensions().received_at)
        .filter(|at| last - at < 86_400_000)
        .min()
        .unwrap();
    let ranges = [
        StatisticsRange {
            start_ms: first,
            end_ms: first + 1,
        },
        StatisticsRange {
            start_ms: recent_start,
            end_ms: last + 1,
        },
    ];
    assert_eq!(
        sources
            .iter()
            .filter(|source| ranges.iter().any(|range| {
                let at = source.request.dimensions().received_at;
                at >= range.start_ms && at < range.end_ms
            }))
            .count(),
        sources.len(),
        "the two public-valid ranges cover all eight facts"
    );
    let memory_before_reads = process_memory();
    let mut samples = Vec::new();
    for range in ranges {
        for view in [OperationsView::Request, OperationsView::Component] {
            let selection = OperationsSelection {
                view,
                grouping: OperationsGrouping::Physical,
                filters: Default::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            };
            let plan = OperationsComparisonPlan::for_custom(
                range,
                StatisticsTimezone::parse("UTC").unwrap(),
                range.end_ms,
                selection,
            )
            .unwrap();
            let query = StatisticsOperationsQuery {
                plan,
                page: StatisticsOperationsPage::default(),
                order: Default::default(),
            };
            let expected = fixture::oracle::range_oracle(sources, selection, range);
            let mut old_result = None;
            for (index, observed) in [false, true, false, true, false, true]
                .into_iter()
                .enumerate()
            {
                let sink = Arc::new(Capture::default());
                let scope = DatabaseObservationScope::new(
                    &database.runtime(),
                    Uuid::new_v4(),
                    sink.clone(),
                );
                let at = Instant::now();
                let future =
                    StatisticsRepository::operations_facts_snapshot(database, query.clone());
                let result = if observed {
                    scope.run(future).await
                } else {
                    future.await
                }
                .unwrap();
                let elapsed_us = at.elapsed().as_micros();
                assert_eq!(
                    result.current.totals, expected,
                    "independent frozen-domain oracle"
                );
                if let Some(prior) = &old_result {
                    assert_eq!(
                        &result, prior,
                        "observation must not change any business result"
                    );
                } else {
                    old_result = Some(result.clone());
                }
                let measurement = observed.then(|| scope.finish_caller());
                samples.push(json!({"range":range,"view":format!("{view:?}"),"sample":index,"observation":observed,
                "warmth":if index==0{"first repository call after fixture/source preparation; not OS-cold"}else{"repeat in same process/fixture"},
                "elapsed_us":elapsed_us.to_string(),"returned_model_rows":result.models.items.len(),
                "measurement":measurement,"result":format!("{:?}",result.current.totals),
                "backend_callbacks":sink.0.lock().unwrap().len()}));
            }
        }
    }
    assert_eq!(
        retained(fixture::login::source_graph(database)),
        facts,
        "all measured reads remain fact-read-only"
    );
    let artifact = json!({"format":1,"baseline_commit":"aee3b4bc79526bf93b5c23541811afffcbd08807",
        "backend":format!("{:?}",database.backend()),"fixture":"operations_statistics/install_21+native4200",
        "requests":sources.len(),"ranges":ranges,"terminal":terminal,"samples":samples,
        "implementation":"current fact queries and atomic terminal Store; independent computation; manual frontend refresh",
        "sql_scope":"owned Runtime callbacks; checkout validation is part of connection elapsed, outside SQL counts",
        "phase_semantics":"SQL active intervals are driver elapsed, not CPU; concurrent operations and phase totals can overlap; no scan row inference",
        "phase_order":["Admission","Decode","Aggregate","Sort","Serialize","SourceAssembly"],
        "memory_boundary":"8-request fixture; bounded phase array; one numeric snapshot per operation; captures limited to these finite samples",
        "process_memory_kib":{"before_reads":memory_before_reads,"after_reads":process_memory(),"scope":"whole test process including fixture/bootstrap; VmHWM is process lifetime peak, not query heap"},
        "facts_preserved":true,"capacity":"SKIPPED_NOT_REQUIRED; no production benefit claim"});
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(std::env::var("CYDER_FACTS_OBSERVATION_OUTPUT").unwrap());
    std::fs::create_dir_all(&directory).unwrap();
    let target = directory.canonicalize().unwrap();
    let original_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../task/evidence/database-facts-only")
        .canonicalize()
        .unwrap();
    assert!(
        !target.starts_with(original_root.join("old-observation")),
        "original measurements are immutable"
    );
    assert!(
        !target.starts_with(original_root.join("baseline")),
        "original baseline is immutable"
    );

    let name = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => "sqlite.json",
        cyder_database::runtime::DatabaseBackendKind::Postgres => "postgres17.json",
    };
    std::fs::write(
        directory.join(name),
        serde_json::to_vec_pretty(&artifact).unwrap(),
    )
    .unwrap();
    println!(
        "FACTS_OBSERVATION {}",
        json!({"backend":format!("{:?}",database.backend()),"requests":sources.len(),"samples":samples.len(),"facts_preserved":true})
    );
}
