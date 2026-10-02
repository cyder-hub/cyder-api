use super::*;
use cyder_database::{
    DatabaseIoConfig,
    runtime::DatabaseRuntime,
    statistics::{StatisticsIngestOutcome, StatisticsRepository},
    terminal_v19::TerminalRequestInputV19,
    terminal_v20::{TerminalRequestInputV20, TerminalStoreV20},
};
use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation},
    request_evidence::{
        RequestRecordId,
        v17::{
            EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
            RequestRecordV17,
        },
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    usage::v2::RequestUsageFact,
    user::UserIdentity,
};

async fn realtime_receipt(database: &TestDatabase, fixture: &Fixture) -> i64 {
    let received_at = fixture.as_of_ms + 1000;
    let record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: RequestRecordId::parse(uuid::Uuid::new_v4().to_string()).unwrap(),
        api_key_id: 8000,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        execution: None,
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Cancelled,
            stage: EvidenceTerminalStageV17::PreDispatch,
            downstream_formed: false,
        },
    })
    .unwrap();
    let graph_input = EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    };
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(fixture.users[0], "pre1_capacity_0").unwrap(),
        graph: graph_input.clone(),
    })
    .unwrap();
    let graph = TerminalRequestInputV19 {
        record_id: RECORD_BASE + REQUESTS + 1,
        api_key_version_id: 9000,
        api_key_credential_id: 10000,
        client_request_id: None,
        client_ip: Some("127.0.0.1".into()),
        logical_model_id: None,
        logical_model_version_id: None,
        requested_model_name: "unidentified-call".into(),
        base_requested_model_name: Some("unidentified-call".into()),
        resolved_patch_suffix: None,
        requested_model_namespace: "PHYSICAL".into(),
        requested_model_variant: "BASE".into(),
        visibility: "not_visible".into(),
        upstream_outcome: "NOT_DISPATCHED".into(),
        actual_response_mode: "NOT_FORMED".into(),
        error_code: Some("REQUEST_CANCELLED".into()),
        received_at,
        persisted_at: received_at + 1,
        total_duration_ms: 1,
        upstream_request_sent_after_ms: None,
        first_response_body_after_ms: None,
        first_token_after_ms: None,
        upstream_request_sent_at: None,
        upstream_response_headers_after_ms: None,
        upstream_first_body_chunk_after_ms: None,
        max_upstream_response_idle_ms: None,
        downstream_route_id: "openai.chat".into(),
        upstream_http_status: None,
        downstream_http_status: None,
        error_http_status: None,
        timeout_phase: None,
        retry_after_seconds: None,
        error_summary: Some("capacity cancellation".into()),
        error_summary_truncated: Some(false),
        error_summary_original_bytes: Some(21),
        channel: None,
        diagnostic_context: None,
        billing_profiles: vec![],
        envelope: EvidenceEnvelopeV19::try_new(graph_input).unwrap(),
    };
    TerminalStoreV20::persist(
        database,
        TerminalRequestInputV20 {
            graph,
            envelope,
            sensitive_content_summary: None,
        },
    )
    .await
    .unwrap();
    RECORD_BASE + REQUESTS + 1
}

pub fn financial_stamp(database: &TestDatabase) -> Vec<String> {
    ["SELECT CAST(COUNT(*) AS TEXT)||':'||CAST(COALESCE(SUM(amount_picos),0) AS TEXT) AS value FROM credit_transaction",
     "SELECT CAST(COUNT(*) AS TEXT)||':'||CAST(COALESCE(SUM(available_amount_picos),0) AS TEXT) AS value FROM credit_balance_projection",
     "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_fact",
     "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_settlement",
     "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_usd_fact"]
        .into_iter().map(|sql|scalar(database,sql)).collect()
}

fn retained_stamp(database: &TestDatabase) -> Vec<String> {
    [format!("SELECT CAST(COUNT(*) AS TEXT)||':'||CAST(SUM(received_at) AS TEXT)||':'||CAST(SUM(record_id) AS TEXT) AS value FROM request_record WHERE record_id<={}",RECORD_BASE+REQUESTS),
     format!("SELECT CAST(COUNT(*) AS TEXT)||':'||CAST(SUM(COALESCE(quantity,0)) AS TEXT) AS value FROM request_usage_quantity WHERE request_record_id<={}",RECORD_BASE+REQUESTS)]
        .iter().map(|sql|scalar(database,sql)).collect()
}

pub async fn run(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    let financial = financial_stamp(database);
    let retained = retained_stamp(database);
    StatisticsRepository::start_full_rebuild(database, fixture.as_of_ms)
        .await
        .unwrap();
    assert!(
        StatisticsRepository::scan_rebuild_batch(database, 501, fixture.as_of_ms)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::pending_items(database, 5001)
            .await
            .is_err()
    );
    let first = StatisticsRepository::scan_rebuild_batch(database, 500, fixture.as_of_ms + 1)
        .await
        .unwrap();
    assert_eq!(first.scanned, 500);
    assert!(!first.reached_upper_bound);
    let state = StatisticsRepository::projection_status(database)
        .await
        .unwrap();
    assert_eq!(state.cursor_request_record_id, Some(RECORD_BASE + 500));
    assert_eq!(state.upper_request_record_id, Some(RECORD_BASE + REQUESTS));
    let live = realtime_receipt(database, fixture).await;
    let work = StatisticsRepository::pending_items_for_request(database, live)
        .await
        .unwrap();
    assert_eq!(work.len(), 3);
    let (scan, live_outcome) = tokio::join!(
        StatisticsRepository::scan_rebuild_batch(database, 500, fixture.as_of_ms + 2),
        async {
            for item in &work {
                StatisticsRepository::ingest_pending_item(database, item, fixture.as_of_ms + 3)
                    .await?;
            }
            Ok::<(), cyder_database::error::PersistenceError>(())
        }
    );
    let mut contention_retries = 0;
    let scan = match scan {
        Ok(value) => value,
        Err(cyder_database::error::PersistenceError::SqliteBusy(_))
            if matches!(backend, Backend::Sqlite) =>
        {
            contention_retries += 1;
            StatisticsRepository::scan_rebuild_batch(database, 500, fixture.as_of_ms + 4)
                .await
                .unwrap()
        }
        Err(error) => panic!("cold scan failed: {error:?}"),
    };
    assert_eq!(scan.scanned, 500);
    match live_outcome {
        Ok(()) => {}
        Err(cyder_database::error::PersistenceError::SqliteBusy(_))
            if matches!(backend, Backend::Sqlite) =>
        {
            // This is the existing worker's durable retry contract: a failed
            // transaction leaves its marker pending. After the competing
            // batch finishes, exactly one serial retry completes that work.
            contention_retries += 1;
            assert!(
                !StatisticsRepository::pending_items_for_request(database, live)
                    .await
                    .unwrap()
                    .is_empty(),
                "busy ingestion must retain unfinished work"
            );
            for item in &work {
                let result =
                    StatisticsRepository::ingest_pending_item(database, item, fixture.as_of_ms + 5)
                        .await
                        .unwrap();
                assert!(matches!(
                    result,
                    StatisticsIngestOutcome::Inserted | StatisticsIngestOutcome::Existing
                ));
            }
        }
        Err(error) => panic!("realtime ingestion failed: {error:?}"),
    }
    for item in &work {
        assert_eq!(
            StatisticsRepository::ingest_pending_item(database, item, fixture.as_of_ms + 6)
                .await
                .unwrap(),
            StatisticsIngestOutcome::Existing
        );
    }
    for n in 1..=10 {
        for item in StatisticsRepository::pending_items_for_request(database, RECORD_BASE + n)
            .await
            .unwrap()
        {
            assert_eq!(
                StatisticsRepository::ingest_pending_item(database, &item, fixture.as_of_ms + 5)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Inserted
            );
            assert_eq!(
                StatisticsRepository::ingest_pending_item(database, &item, fixture.as_of_ms + 6)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Existing
            );
        }
    }
    let state = StatisticsRepository::projection_status(database)
        .await
        .unwrap();
    assert_eq!(state.cursor_request_record_id, Some(RECORD_BASE + 1000));
    assert_eq!(state.upper_request_record_id, Some(RECORD_BASE + REQUESTS));
    assert_eq!(state.rebuild_status, "RUNNING");
    assert!(
        !StatisticsRepository::complete_rebuild_if_drained(database, fixture.as_of_ms + 7)
            .await
            .unwrap()
    );
    assert_eq!(financial_stamp(database), financial);
    assert_eq!(retained_stamp(database), retained);
    // Reconnect the same current schema with a new normal database owner. The
    // retained million rows and the partial cursor survive the drain/restart.
    let generator = Arc::clone(database.runtime().id_generator());
    database.runtime().close_and_drain().await;
    let reopened = DatabaseRuntime::connect(
        database.database_url(),
        5,
        DatabaseIoConfig::default(),
        generator,
    )
    .await
    .unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&reopened)
            .await
            .unwrap()
            .cursor_request_record_id,
        Some(RECORD_BASE + 1000)
    );
    let resumed = StatisticsRepository::scan_rebuild_batch(&reopened, 500, fixture.as_of_ms + 8)
        .await
        .unwrap();
    assert_eq!(resumed.scanned, 500);
    assert!(!resumed.reached_upper_bound);
    assert_eq!(
        StatisticsRepository::projection_status(&reopened)
            .await
            .unwrap()
            .cursor_request_record_id,
        Some(RECORD_BASE + 1500)
    );
    let mut query = verify::query(
        fixture,
        0,
        cyder_domain::statistics::self_statistics::SelfStatisticsPreset::Today,
        Default::default(),
    );
    query.to_ms = fixture.as_of_ms + 2000;
    query.buckets = vec![cyder_database::statistics::StatisticsBucketRange {
        start_ms: query.from_ms,
        end_ms: query.to_ms,
    }];
    let snapshot = StatisticsRepository::self_usage_snapshot(&reopened, query)
        .await
        .unwrap();
    assert!(!snapshot.coverage_complete);
    assert_eq!(snapshot.totals.requests.cancelled_count, 1);
    assert_eq!(snapshot.totals.wallet.unknown_requests, 1);
    assert_eq!(snapshot.totals.wallet.known_debit_picos, 0);
    assert_eq!(financial_stamp(database), financial);
    assert_eq!(retained_stamp(database), retained);
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"cold_rebuild":"bounded-partial","retained_million_requests":REQUESTS,"scan_batches":[500,500,500],"cursor_after_restart":1500,"full_rebuild_complete":false,"realtime_v20_requests":1,"duplicate_ingestion":"unchanged","financial_sources":"unchanged","sqlite_transient_contention_retries":contention_retries})
    );
    reopened.close_and_drain().await;
}
