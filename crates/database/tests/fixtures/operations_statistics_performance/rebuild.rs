use super::*;
use cyder_database::statistics::{StatisticsIngestOutcome, StatisticsRepository};
use cyder_database::{DatabaseIoConfig, runtime::DatabaseRuntime};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Instant};

// The source digest traverses bounded request-ID pages. Neither this fixture nor
// the production projection loader retains the full fact set in application RAM.
pub fn source_digest(database: &TestDatabase, fixture: &Fixture) -> String {
    enum Connection {
        Sqlite(SqliteConnection),
        Postgres(PgConnection),
    }
    impl Connection {
        fn rows(&mut self, sql: String) -> Vec<ValueRow> {
            match self {
                Self::Sqlite(conn) => diesel::sql_query(sql).load::<ValueRow>(conn).unwrap(),
                Self::Postgres(conn) => diesel::sql_query(sql).load::<ValueRow>(conn).unwrap(),
            }
        }
    }
    let sqlite = matches!(
        database.backend(),
        cyder_database::runtime::DatabaseBackendKind::Sqlite
    );
    let mut connection = if sqlite {
        Connection::Sqlite(SqliteConnection::establish(database.database_url()).unwrap())
    } else {
        Connection::Postgres(PgConnection::establish(database.database_url()).unwrap())
    };
    let mut digest = Sha256::new();
    for (table, id) in [
        ("request_record", "record_id"),
        ("request_record_detail", "request_record_id"),
        ("request_channel_api_snapshot", "request_record_id"),
        ("request_diagnostic_context", "request_record_id"),
        ("request_execution_component", "request_record_id"),
        ("request_usage_fact", "request_record_id"),
        ("request_usage_quantity", "request_record_id"),
        ("cost_fact", "request_record_id"),
        ("cost_component", "request_record_id"),
        ("cost_issue", "request_record_id"),
        ("cost_usd_fact", "request_record_id"),
        ("cost_usd_component", "request_record_id"),
        ("credit_settlement", "request_record_id"),
        ("credit_settlement_component", "request_record_id"),
        ("credit_transaction", "request_record_id"),
        ("credit_account", ""),
        ("credit_balance_projection", ""),
    ] {
        digest.update(table.as_bytes());
        digest.update([0]);
        let expression = if sqlite {
            let columns = connection.rows(format!(
                "SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"
            ));
            format!("json_object({})",columns.iter().map(|c|format!("'{}',CASE WHEN typeof(t.\"{}\")='blob' THEN hex(t.\"{}\") ELSE t.\"{}\" END",c.value,c.value,c.value,c.value)).collect::<Vec<_>>().join(","))
        } else {
            "CAST(row_to_json(t) AS TEXT)".to_owned()
        };
        let mut consume = |rows: Vec<ValueRow>| {
            for row in rows {
                digest.update(row.value.as_bytes());
                digest.update([0]);
            }
        };
        if id.is_empty() {
            let rows = connection.rows(format!(
                "SELECT {expression} AS value FROM {table} t ORDER BY 1"
            ));
            assert!(
                rows.len() <= 3,
                "two fixture subjects plus the optional production admin"
            );
            consume(rows);
            continue;
        }
        if table == "credit_transaction" {
            let rows=connection.rows(format!("SELECT {expression} AS value FROM {table} t WHERE request_record_id IS NULL ORDER BY 1"));
            assert_eq!(
                rows.len(),
                2,
                "native opening grants are nonempty financial evidence"
            );
            consume(rows);
        }
        for first in (1..=fixture.requests()).step_by(500) {
            let last = (first + 499).min(fixture.requests());
            let rows=connection.rows(format!("SELECT {expression} AS value FROM {table} t WHERE {id} BETWEEN {} AND {} ORDER BY 1",RECORD_BASE+first,RECORD_BASE+last));
            if table == "request_record" {
                assert_eq!(rows.len(), (last - first + 1) as usize);
            }
            assert!(
                rows.len()
                    <= 500
                        * cyder_domain::usage::v2::MAX_USAGE_COMPONENTS
                        * cyder_domain::usage::v2::MAX_QUANTITIES_PER_COMPONENT
            );
            consume(rows);
        }
    }
    format!("{:x}", digest.finalize())
}

pub async fn run(
    database: &TestDatabase,
    backend: Backend,
    fixture: &Fixture,
) -> Arc<DatabaseRuntime> {
    let mut runtime = database.runtime();
    let before = source_digest(database, fixture);
    let started = Instant::now();
    StatisticsRepository::start_full_rebuild(&runtime, fixture.as_of_ms)
        .await
        .unwrap();
    assert!(
        StatisticsRepository::scan_rebuild_batch(&runtime, 501, fixture.as_of_ms)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::pending_items(&runtime, 5001)
            .await
            .is_err()
    );
    let mut scanned = 0;
    let mut restarted = false;
    let mut live_ingested = 0;
    let mut ingested = 0;
    loop {
        let progress = StatisticsRepository::scan_rebuild_batch(&runtime, 500, fixture.as_of_ms)
            .await
            .unwrap();
        assert!(progress.scanned <= 500);
        scanned += progress.scanned;
        if !restarted {
            assert_eq!(scanned, 500);
            assert!(
                !StatisticsRepository::complete_rebuild_if_drained(&runtime, fixture.as_of_ms)
                    .await
                    .unwrap()
            );
            let state = StatisticsRepository::projection_status(&runtime)
                .await
                .unwrap();
            assert_eq!(state.cursor_request_record_id, Some(RECORD_BASE + 500));
            let generator = Arc::clone(runtime.id_generator());
            runtime.close_and_drain().await;
            runtime = DatabaseRuntime::connect(
                database.database_url(),
                5,
                DatabaseIoConfig::default(),
                generator,
            )
            .await
            .unwrap()
            .into();
            assert_eq!(
                StatisticsRepository::projection_status(&runtime)
                    .await
                    .unwrap()
                    .cursor_request_record_id,
                state.cursor_request_record_id
            );
            let live = super::realtime::realtime_receipt(&runtime, fixture).await;
            let report = StatisticsRepository::ingest_request_batch(
                &runtime,
                vec![live],
                fixture.as_of_ms + 1001,
            )
            .await
            .unwrap();
            assert!(report.failed.is_empty() && report.deferred.is_empty());
            live_ingested = report
                .committed
                .into_iter()
                .flat_map(|r| r.outcomes)
                .filter(|(_, o)| *o == StatisticsIngestOutcome::Inserted)
                .count();
            let replay = StatisticsRepository::ingest_request_batch(
                &runtime,
                vec![live],
                fixture.as_of_ms + 1002,
            )
            .await
            .unwrap();
            assert!(replay.failed.is_empty() && replay.deferred.is_empty());
            assert!(
                replay
                    .committed
                    .into_iter()
                    .flat_map(|r| r.outcomes)
                    .all(|(_, o)| o == StatisticsIngestOutcome::Existing)
            );
            assert_eq!(live_ingested, 3);
            assert_eq!(
                source_digest(database, fixture),
                before,
                "real-time append preserves the bounded retained fixture graph"
            );
            restarted = true;
            println!(
                "{}",
                serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"restart_cursor":500,"real_time_v20_receipts":1,"duplicate_ingestion":"unchanged"})
            );
        }
        loop {
            let pending = StatisticsRepository::pending_requests_page(&runtime, None, None, 250)
                .await
                .unwrap();
            if pending.is_empty() {
                break;
            }
            for chunk in pending.chunks(32) {
                let ids: Vec<_> = chunk.iter().map(|r| r.cursor.request_record_id).collect();
                let mut report =
                    StatisticsRepository::ingest_request_batch(&runtime, ids, fixture.as_of_ms)
                        .await
                        .unwrap();
                loop {
                    assert!(report.failed.is_empty() && report.stopped_with.is_none());
                    for request in report.committed {
                        for (_, outcome) in request.outcomes {
                            assert_ne!(outcome, StatisticsIngestOutcome::Pending);
                            ingested += usize::from(outcome == StatisticsIngestOutcome::Inserted);
                        }
                    }
                    let Some(continuation) = report.continuation else {
                        assert!(report.deferred.is_empty());
                        break;
                    };
                    let control = cyder_database::statistics::StatisticsBatchControl::new(
                        Instant::now() + std::time::Duration::from_secs(5),
                    );
                    report = StatisticsRepository::resume_request_batch(
                        &runtime,
                        continuation,
                        fixture.as_of_ms,
                        control,
                    )
                    .await
                    .unwrap();
                }
            }
        }

        if scanned % 1000 == 0 || progress.reached_upper_bound {
            println!(
                "{}",
                serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"rebuild_scanned":scanned,"ingested_markers":ingested,"elapsed_seconds":started.elapsed().as_secs_f64(),"peak_rss_kib":peak_rss()})
            );
        }
        if progress.reached_upper_bound {
            break;
        }
    }
    assert_eq!(scanned as i64, fixture.requests());
    assert_eq!(ingested as i64, fixture.requests() * 3);
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(&runtime, fixture.as_of_ms)
            .await
            .unwrap()
    );
    let state = StatisticsRepository::projection_status(&runtime)
        .await
        .unwrap();
    assert_eq!(state.rebuild_status, "COMPLETED");
    assert_eq!(
        state.cursor_request_record_id,
        Some(RECORD_BASE + fixture.requests())
    );
    assert_eq!(state.pending_count, 0);
    assert_eq!(
        source_digest(database, fixture),
        before,
        "rebuild preserves canonical and source/financial facts"
    );
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"full_rebuild_complete":true,"seconds":started.elapsed().as_secs_f64(),"source_digest":before,"peak_rss_kib":peak_rss()})
    );
    use diesel::connection::SimpleConnection;
    match backend {
        Backend::Sqlite => SqliteConnection::establish(database.database_url())
            .unwrap()
            .batch_execute("ANALYZE;")
            .unwrap(),
        Backend::Postgres => PgConnection::establish(database.database_url())
            .unwrap()
            .batch_execute("ANALYZE;")
            .unwrap(),
    }
    assert!(restarted);
    assert_eq!(live_ingested, 3);
    runtime
}
pub fn peak_rss() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmHWM:")
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse().ok())
        })
        .unwrap()
}
