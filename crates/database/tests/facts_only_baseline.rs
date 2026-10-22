//! Finite facts-only transition baseline. Never connects to a product database.
#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;
#[path = "fixtures/facts_observation/mod.rs"]
mod observation_baseline;

use cyder_database::{
    TestDatabase, runtime::DatabaseBackendKind, source27_statistics::StatisticsRepository,
    terminal_v20::TerminalStoreV20,
};
use cyder_domain::statistics::{StatisticsRange, operations::*};
use fixture::baseline::accounting::snapshot::rows;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PG_DATABASE: &str = "cyder_facts_only_baseline_test";
const REMOVED: &[&str] = &[
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_usage_rollup_minute",
    "metric_http_status_rollup_minute",
    "cost_analysis_request_projection",
    "cost_analysis_component_projection",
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
    "statistics_ingest_state",
    "statistics_rebuild_state",
    "statistics_operations_key",
    "statistics_operations_request",
    "statistics_operations_usage",
    "statistics_operations_quantity",
    "statistics_operations_quality",
    "statistics_operations_histogram",
    "statistics_operations_money",
    "statistics_operations_money_state",
    "statistics_projection_summary_control",
    "statistics_projection_summary_shard",
    "cost_usd_backfill_run",
];

fn sha(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

fn catalog(database: &TestDatabase) -> Value {
    match database.backend() {
        DatabaseBackendKind::Sqlite => json!({
            "objects": rows(database, "SELECT type||':'||name||':'||tbl_name||':'||COALESCE(sql,'~') AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name"),
            "foreign_keys": rows(database, "SELECT m.name||':'||p.id||':'||p.seq||':'||p.\"table\"||':'||p.\"from\"||':'||COALESCE(p.\"to\",'~')||':'||p.on_update||':'||p.on_delete AS value FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) p WHERE m.type='table' ORDER BY m.name,p.id,p.seq"),
        }),
        DatabaseBackendKind::Postgres => json!({
            "columns": rows(database, "SELECT table_name||':'||ordinal_position||':'||column_name||':'||data_type||':'||udt_name||':'||is_nullable||':'||COALESCE(column_default,'~') AS value FROM information_schema.columns WHERE table_schema=current_schema() ORDER BY table_name,ordinal_position"),
            "constraints": rows(database, "SELECT c.relname||':'||n.conname||':'||pg_get_constraintdef(n.oid) AS value FROM pg_constraint n JOIN pg_class c ON c.oid=n.conrelid JOIN pg_namespace s ON s.oid=c.relnamespace WHERE s.nspname=current_schema() ORDER BY c.relname,n.conname"),
            "indexes": rows(database, "SELECT tablename||':'||indexname||':'||indexdef AS value FROM pg_indexes WHERE schemaname=current_schema() ORDER BY tablename,indexname"),
            "triggers": rows(database, "SELECT c.relname||':'||t.tgname||':'||pg_get_triggerdef(t.oid) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace s ON s.oid=c.relnamespace WHERE s.nspname=current_schema() AND NOT t.tgisinternal ORDER BY c.relname,t.tgname"),
            "functions": rows(database, "SELECT p.proname||':'||pg_get_function_identity_arguments(p.oid)||':'||pg_get_functiondef(p.oid) AS value FROM pg_proc p JOIN pg_namespace s ON s.oid=p.pronamespace WHERE s.nspname=current_schema() AND p.prokind='f' ORDER BY p.proname,p.oid"),
        }),
    }
}

async fn capture(database: &TestDatabase) {
    let (_, sources) = fixture::install_21(database).await;
    fixture::start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    database.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2)").await.unwrap();
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let graph = fixture::transition::v19::mixed_input(database, mixed, scheduled, 4200).await;
    let write_before =
        observation_baseline::enabled().then(|| fixture::login::source_graph(database));
    let write_sink = std::sync::Arc::new(observation_baseline::Capture::default());
    let write_scope = cyder_database::runtime::observation::DatabaseObservationScope::new(
        &database.runtime(),
        uuid::Uuid::new_v4(),
        write_sink.clone(),
    );
    let input = fixture::native(graph, database);
    let at = std::time::Instant::now();
    if observation_baseline::enabled() {
        write_scope
            .run(TerminalStoreV20::persist(database, input))
            .await
            .unwrap();
    } else {
        TerminalStoreV20::persist(database, input).await.unwrap();
    }
    let write_elapsed = at.elapsed().as_micros();
    let before = fixture::login::source_graph(database);
    assert_eq!(before.len(), 85);
    assert_eq!(REMOVED.len(), 29);
    for table in REMOVED {
        assert!(
            !before.contains_key(*table),
            "retired table {table} remains"
        );
    }
    let retained = before
        .iter()
        .filter(|(name, _)| !REMOVED.contains(&name.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(retained.len(), 85);
    assert_eq!(
        retained.iter().map(|(_, (columns, _))| columns.len()).max(),
        Some(28)
    );
    for exception in [
        "credit_balance_projection",
        "request_transform_segment_projection",
        "request_transform_issue_projection",
    ] {
        assert!(retained.iter().any(|(name, _)| name.as_str() == exception));
    }
    let mut summaries = BTreeMap::new();
    for (name, (columns, values)) in &retained {
        // Length-delimited row encoding is sorted; export only the digest, never
        // the credential, Secret, request body or ciphertext used to compute it.
        summaries.insert(
            name.to_string(),
            json!({
                "columns": columns, "rows": values.len(),
                "sha256": sha(&serde_json::to_vec(values).unwrap()),
            }),
        );
    }
    let request_ids = rows(
        database,
        "SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY record_id",
    );
    use cyder_database::source27_statistics::facts::{FactReadPlan, StatisticsFacts};
    let selection = OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: Default::default(),
    };
    let frozen = StatisticsFacts::fold(
        database,
        FactReadPlan::lifetime(selection).unwrap(),
        vec![],
        |items, source| {
            items.push(source);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(frozen.len(), request_ids.len());
    let first = frozen
        .iter()
        .map(|s| s.request.dimensions().received_at)
        .min()
        .unwrap();
    let last = frozen
        .iter()
        .map(|s| s.request.dimensions().received_at)
        .max()
        .unwrap();
    let mut outputs = BTreeMap::new();
    for view in [OperationsView::Request, OperationsView::Component] {
        for (label, range) in [
            (
                "all",
                StatisticsRange {
                    start_ms: first,
                    end_ms: last + 1,
                },
            ),
            (
                "exclude_last",
                StatisticsRange {
                    start_ms: first,
                    end_ms: last,
                },
            ),
            (
                "last_only",
                StatisticsRange {
                    start_ms: last,
                    end_ms: last + 1,
                },
            ),
            (
                "empty",
                StatisticsRange {
                    start_ms: last + 1,
                    end_ms: last + 2,
                },
            ),
        ] {
            let selected = OperationsSelection {
                view,
                grouping: OperationsGrouping::Physical,
                filters: OperationsFilters::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            };
            let value = fixture::oracle::range_oracle(&frozen, selected, range);
            // Debug has only frozen business numbers/labels, not input payloads.
            outputs.insert(format!("{view:?}/{label}"), format!("{value:?}"));
        }
    }
    let source = frozen
        .iter()
        .find(|source| source.request.dimensions().request_record_id == 4200)
        .unwrap();
    let selected = OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        filters: Default::default(),
        money_metric: OperationsMoneyMetric::WalletDebit,
    };
    let cell = source.contribution(selected).unwrap().total;
    assert_eq!(cell.request.counts.total().unwrap(), 1);
    assert_eq!(cell.usage.component_count, 2);
    let native_debit = rows(database, "SELECT CAST(-amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=4200 AND kind='COST_DEBIT'")[0].parse::<i128>().unwrap();
    assert_eq!(
        cell.money
            .wallet
            .unwrap()
            .currencies
            .values()
            .map(|v| v.known_debit_picos)
            .sum::<i128>(),
        native_debit
    );
    assert_eq!(
        fixture::login::source_graph(database),
        before,
        "oracle must be read-only"
    );
    let artifact = json!({
        "format": 1, "baseline_commit": "aee3b4bc79526bf93b5c23541811afffcbd08807",
        "backend": format!("{:?}", database.backend()), "fixture": "operations_statistics/install_21+native4200",
        "migration_versions": fixture::baseline::markers(database),
        "approved_removed_tables": REMOVED, "retained_tables": summaries,
        "catalog": catalog(database), "domain_oracle": outputs,
        "request_ids": request_ids, "native_wallet_debit_picos": native_debit.to_string(),
        "digest_encoding": "backend-local sorted length-delimited all-column rows; SHA256 of JSON array; not comparable across engines",
        "scale": "finite correctness fixture; million-scale SKIPPED_NOT_REQUIRED",
    });
    assert_eq!(artifact["migration_versions"].as_array().unwrap().len(), 27);
    if let Ok(directory) = std::env::var("CYDER_FACTS_BASELINE_OUTPUT") {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(directory);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        let resolved = directory.canonicalize().unwrap();
        assert_ne!(
            resolved,
            root.join("task/evidence/database-facts-only/baseline")
                .canonicalize()
                .unwrap(),
            "historical baseline must never be overwritten"
        );
        assert_ne!(
            resolved,
            root.join("task/evidence/database-facts-only/old-observation")
                .canonicalize()
                .unwrap(),
            "historical old-observation must never be overwritten"
        );
        let filename = match database.backend() {
            DatabaseBackendKind::Sqlite => "sqlite.json",
            DatabaseBackendKind::Postgres => "postgres17.json",
        };
        std::fs::write(
            directory.join(filename),
            serde_json::to_vec_pretty(&artifact).unwrap(),
        )
        .unwrap();
    }
    println!(
        "FACTS_BASELINE {}",
        json!({"tables":before.len(),"retained":retained.len(),"requests":request_ids.len(),"oracle_cases":outputs.len(),"native_wallet_debit_picos":native_debit.to_string()})
    );
    if let Some(write_before) = write_before {
        let terminal = json!({"elapsed_us":write_elapsed.to_string(),"measurement":write_scope.finish_caller(),
            "table_deltas":observation_baseline::writer_delta(&write_before, &before),
            "delta_semantics":"row-count deltas and changed retained row values; not driver affected-row or scan counters",
            "wallet_debit_picos":native_debit.to_string(),"backend_callbacks":write_sink.0.lock().unwrap().len()});
        observation_baseline::measure_reads(database, &frozen, terminal).await;
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_finite_facts_catalog_and_money_baseline() {
    capture(&TestDatabase::new_sqlite_source16_default("facts-baseline.sqlite").await).await;
}

#[tokio::test]
#[ignore = "requires the guarded loopback PostgreSQL 17 test database"]
async fn postgres17_finite_facts_catalog_and_money_baseline() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    capture(&TestDatabase::new_postgres_source16(&url).await).await;
}
