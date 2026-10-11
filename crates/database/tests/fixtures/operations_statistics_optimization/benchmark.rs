use super::{NOW, Shape, driver, observe, resources, verify};
use cyder_database::{runtime::DatabaseMeasurement, statistics::StatisticsRepository};
use serde_json::{Value, json};
use std::time::Instant;

pub async fn run(sqlite: bool) {
    run_selected(sqlite, false, false, false).await;
}

pub async fn diagnostic(sqlite: bool) {
    run_selected(sqlite, true, false, false).await;
}

/// Five-sample early screening of the first two full-flow groups. A passing
/// screen does not replace the complete two-round performance acceptance.
pub async fn dense32_screening(sqlite: bool) {
    run_selected(sqlite, false, true, false).await;
}

/// The small scenes still failing the latest full gate, with the same seed,
/// ingestion, status reads and source/oracle checks as the complete benchmark.
pub async fn regression_screening(sqlite: bool) {
    run_selected(sqlite, false, false, true).await;
}

async fn run_selected(
    sqlite: bool,
    diagnostic: bool,
    dense32_screening: bool,
    regression_screening: bool,
) {
    assert!(
        cfg!(target_os = "linux"),
        "bounded resource evidence currently requires Linux"
    );
    let backend = if sqlite { "sqlite" } else { "postgres17" };
    println!(
        "OPT_CONTEXT {}",
        json!({
            "backend": backend, "debug_assertions": cfg!(debug_assertions), "schema_epoch": 3,
            "diagnostic_only": diagnostic,
            "dense32_screening_only": dense32_screening,
            "regression_screening_only": regression_screening,
            "pool_size": 5, "ingest_concurrency": if sqlite { 1 } else { 2 },
            "source_request_ceiling": if dense32_screening || (regression_screening && sqlite) { 32 } else if diagnostic || regression_screening { 256 } else { 1024 },
            "sample_sizes": if dense32_screening || (regression_screening && sqlite) { json!([32]) } else if diagnostic || regression_screening { json!([32,256]) } else { json!([32,256,1024]) },
            "warmups": 1, "measurements": if diagnostic { 2 } else { 5 },
            "profiles": if diagnostic { json!(["plain"]) } else { json!(["plain","key_probe"]) },
            "sqlite": if sqlite { json!({"journal":"WAL","source_synchronous":"FULL","projection_synchronous":"NORMAL"}) } else { Value::Null },
            "prepare_coverage": "actual CacheQuery events; uncached prepare count and isolated prepare duration unavailable",
            "checksum_algorithm": "all columns; primary-key ordered pages of 500; per-table SHA256",
            "rss_metrics": "legacy /proc/status VmRSS retained as approximate; additional /proc/self/smaps_rollup page-table RSS sampled in the same10ms window; sampler overhead is included in ingestion observations",
            "million": "SKIPPED_NOT_REQUIRED", "hundred_thousand": "NOT_RUN", "capacity_claim": false
        })
    );
    for shape in [Shape::Dense, Shape::Sparse] {
        for requests in [32, 256, 1024] {
            for probe in [false, true] {
                if regression_screening
                    && if sqlite {
                        !matches!((shape, requests), (Shape::Sparse, 32))
                    } else {
                        !matches!(
                            (shape, requests, probe),
                            (Shape::Dense, 32, false) | (Shape::Dense, 256, true)
                        )
                    }
                {
                    continue;
                }
                if dense32_screening && !matches!((shape, requests), (Shape::Dense, 32)) {
                    continue;
                }
                if diagnostic
                    && (probe
                        || !matches!((shape, requests), (Shape::Dense, 32) | (Shape::Sparse, 256)))
                {
                    continue;
                }
                let mut samples = Vec::new();
                let measurements = if diagnostic { 2 } else { 5 };
                for index in 0..=measurements {
                    let seeded = Instant::now();
                    let (database, ids, terminal_us) = super::seed::populate_observed(
                        super::fresh_database(sqlite).await,
                        shape,
                        requests,
                    )
                    .await;
                    driver::prepare_pending(&database, &ids).await;
                    if probe {
                        observe::install_probe(&database).await;
                    }
                    let setup_us = resources::micros(seeded);
                    let before = observe::source_digest(&database);
                    let context = observe::context(&database);
                    let summary_before = observe::summary_revisions(&database);
                    let pending_before = StatisticsRepository::projection_status(&database)
                        .await
                        .unwrap()
                        .pending_count;
                    let measurement = DatabaseMeasurement::default();
                    database
                        .runtime()
                        .set_test_measurement(Some(measurement.clone()));
                    let sampler = resources::Sampler::start(!sqlite);
                    let started = Instant::now();
                    let attempted_markers = driver::drain(&database).await;
                    assert!(
                        StatisticsRepository::complete_rebuild_if_drained(&database, NOW + 3)
                            .await
                            .unwrap()
                    );
                    let elapsed_us = resources::micros(started);
                    let ingest = measurement.snapshot();
                    database.runtime().set_test_measurement(None);
                    let resources = sampler.finish().await;
                    let summary_after = observe::summary_revisions(&database);
                    let summary_updates =
                        summary_before.zip(summary_after).map(|(before, after)| {
                            (
                                after.0.checked_sub(before.0).unwrap(),
                                after.1.checked_sub(before.1).unwrap(),
                            )
                        });
                    let state = StatisticsRepository::projection_status(&database)
                        .await
                        .unwrap();
                    assert_eq!(state.pending_count, 0);
                    assert_eq!(ingest.query_errors, 0);
                    let mut page_state_us = Vec::new();
                    let mut projection_state_us = Vec::new();
                    for _ in 0..5 {
                        let at = Instant::now();
                        StatisticsRepository::operations_state_probe(&database)
                            .await
                            .unwrap();
                        page_state_us.push(resources::micros(at));
                        let at = Instant::now();
                        StatisticsRepository::projection_status(&database)
                            .await
                            .unwrap();
                        projection_state_us.push(resources::micros(at));
                    }
                    let updates = probe.then(|| observe::key_updates(&database));
                    let (projection_digest, projection_rows) =
                        observe::projection_digest(&database);
                    verify::oracle(&database, &ids).await;
                    assert_eq!(
                        observe::source_digest(&database),
                        before,
                        "bounded source and finance preservation"
                    );
                    assert_eq!(
                        super::scalar(&database, "SELECT COUNT(*) AS value FROM request_record")
                            as usize,
                        requests
                    );
                    let sample = json!({
                        "backend": backend, "shape": shape, "requests": requests,
                        "diagnostic_only": diagnostic,
                        "profile": if probe {"key_probe"} else {"plain"},
                        "sample": index, "warmup": index==0, "setup_us": setup_us,
                        "elapsed_us": elapsed_us, "attempted_markers": attempted_markers,
                        "pending_before":pending_before, "pending_after":state.pending_count,
                        "awaiting_usd_after":state.awaiting_usd_count,
                        "ingest":ingest, "resources": resources,
                        "client_write_sql_upper_bound":ingest.writes.checked_add(ingest.query_format_errors).unwrap(),
                        "page_state_us":page_state_us, "projection_state_us":projection_state_us,
                        "key_updates":updates.map(|v|v.0), "unchanged_key_updates":updates.map(|v|v.1),
                        "probe_internal_row_writes":updates.map(|v|v.0),
                        "summary_internal_row_updates":summary_updates.map(|v|v.0),
                        "summary_control_row_updates":summary_updates.map(|v|v.1),
                        "summary_phase":if summary_before.is_some() {"installed"} else {"not installed"},
                        "database_context":context, "native_terminal_us":terminal_us,
                        "projection_rows":projection_rows, "projection_digest":projection_digest,
                        "source_digest":before, "oracle":"passed", "source_preservation":"passed"
                    });
                    println!("OPT_SAMPLE {sample}");
                    if index > 0 {
                        samples.push(sample);
                    }
                    database.runtime().close_and_drain().await;
                }
                if !diagnostic {
                    let summary = summary(backend, shape, requests, probe, &samples);
                    println!("OPT_SUMMARY {summary}");
                }
            }
        }
    }
}

fn summary(backend: &str, shape: Shape, requests: usize, probe: bool, samples: &[Value]) -> Value {
    assert_eq!(samples.len(), 5);
    let mut result = json!({"backend":backend,"shape":shape,"requests":requests,"profile":if probe {"key_probe"} else {"plain"},"samples":5});
    for (name, path) in [
        ("elapsed_us", vec!["elapsed_us"]),
        ("client_sql", vec!["ingest", "queries"]),
        ("client_write_sql", vec!["ingest", "writes"]),
        (
            "client_write_sql_upper_bound",
            vec!["client_write_sql_upper_bound"],
        ),
        ("query_format_errors", vec!["ingest", "query_format_errors"]),
        ("transactions", vec!["ingest", "transaction_begins"]),
        ("source_assemblies", vec!["ingest", "source_assemblies"]),
        ("prepared_expansions", vec!["ingest", "prepared_expansions"]),
        ("cache_preparations", vec!["ingest", "cache_preparations"]),
        (
            "client_sampled_peak_rss_kib",
            vec!["resources", "client_sampled_peak_rss_kib"],
        ),
        (
            "client_sampled_peak_smaps_rss_kib",
            vec!["resources", "client_sampled_peak_smaps_rss_kib"],
        ),
        ("client_cpu_ticks", vec!["resources", "client_cpu_ticks"]),
        (
            "postgres_sampled_peak_cgroup_bytes",
            vec!["resources", "postgres_sampled_peak_cgroup_bytes"],
        ),
        (
            "postgres_cgroup_cpu_us",
            vec!["resources", "postgres_cgroup_cpu_us"],
        ),
        ("key_updates", vec!["key_updates"]),
        ("unchanged_key_updates", vec!["unchanged_key_updates"]),
        (
            "summary_internal_row_updates",
            vec!["summary_internal_row_updates"],
        ),
        (
            "summary_control_row_updates",
            vec!["summary_control_row_updates"],
        ),
    ] {
        let values = samples
            .iter()
            .filter_map(|sample| path.iter().fold(sample, |v, key| &v[*key]).as_u64())
            .collect::<Vec<_>>();
        if values.len() != 5 {
            result[name] = Value::Null;
            continue;
        }
        let mut sorted = values.clone();
        sorted.sort_unstable();
        result[name] = json!({"raw":values,"median":sorted[2],"max":sorted[4]});
    }
    result
}
