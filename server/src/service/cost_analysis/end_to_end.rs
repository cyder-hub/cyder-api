use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
    response::Response,
};
use chrono::Utc;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    config::{ClientIdentityConfig, CostAnalysisConfig},
    controller::create_manager_router,
    cost::rating::{CostFactDraft, RatingFingerprint, RatingTrigger},
    database::{
        TestDatabase,
        cost_analysis::CostAnalysisRepository,
        cost_fact::CostFactRepository,
        reported_cost_evidence::ReportedCostEvidenceRepository,
        request_record::{
            PersistOutcome, RequestRecordRepository, parse_error_record_fixture,
            success_record_fixture,
        },
        runtime::DatabaseWorkload,
        usage_fact::UsageFactRepository,
    },
    ingress::client_identity::ClientIdentityResolver,
    schema::enum_def::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestStreamMode, ResponseVisibility, UpstreamOutcome, UpstreamProfileType,
        UpstreamProtocol,
    },
    service::{
        app_state::{AppState, create_test_app_state},
        request_evidence::{ErrorFacts, EvidenceEnvelopeV10, TerminalOutcome},
    },
};

use super::{
    CostAnalysisError, CostAnalysisExportPreviewRequest, CostAnalysisExportRequest,
    CostAnalysisFilter, CostAnalysisGapCode, CostAnalysisInterval, CostAnalysisQueryRequest,
    CostAnalysisReconciliationRequest, CostAnalysisScopeRequest, CostAnalysisService,
    CostAnalysisTimeRange,
};

const START: i64 = 1_700_500_000_000;
const END: i64 = START + 60_000;

fn envelope(record: crate::service::request_evidence::RequestRecord) -> EvidenceEnvelopeV10 {
    EvidenceEnvelopeV10::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
        .expect("end-to-end request facts should form a valid V10 envelope")
}

fn protocol_envelope(
    ordinal: u8,
    downstream: DownstreamProtocol,
    upstream: UpstreamProtocol,
    profile: UpstreamProfileType,
    streaming: bool,
) -> EvidenceEnvelopeV10 {
    let request_id = format!("75c50000-0000-4000-8000-{ordinal:012x}");
    let mut record = success_record_fixture(&request_id, START + i64::from(ordinal) * 1_000);
    record.downstream_protocol = downstream;
    let source = record
        .target
        .as_mut()
        .and_then(|target| target.source.as_mut())
        .expect("generation fixture should have a selected source");
    source.upstream_protocol = upstream;
    source.profile_type = profile;
    if streaming {
        record.stream_mode = RequestStreamMode::Streaming;
        record.actual_response_mode = ActualResponseMode::Streaming;
    }
    envelope(record)
}

fn error_envelope() -> EvidenceEnvelopeV10 {
    let mut record = success_record_fixture("75c50000-0000-4000-8000-000000000005", START + 5_000);
    record.upstream_outcome = UpstreamOutcome::Failed;
    record.downstream_http_status = Some(502);
    record.outcome = TerminalOutcome::error(
        ExecutionStage::UpstreamResponse,
        ResponseVisibility::NotVisible,
        ErrorFacts::try_new(
            ProxyErrorCode::UpstreamServiceError,
            502,
            None,
            None,
            "controlled upstream failed",
        )
        .unwrap(),
    )
    .unwrap();
    envelope(record)
}

fn cancelled_envelope() -> EvidenceEnvelopeV10 {
    let mut record = success_record_fixture("75c50000-0000-4000-8000-000000000006", START + 6_000);
    record.stream_mode = RequestStreamMode::Streaming;
    record.actual_response_mode = ActualResponseMode::Streaming;
    record.upstream_outcome = UpstreamOutcome::Indeterminate;
    record.downstream_http_status = Some(499);
    record.outcome = TerminalOutcome::cancelled(
        ExecutionStage::DownstreamSend,
        ResponseVisibility::BodyStarted,
        ErrorFacts::try_new(
            ProxyErrorCode::ClientCancelledError,
            499,
            None,
            None,
            "controlled client cancellation",
        )
        .unwrap(),
    )
    .unwrap();
    envelope(record)
}

fn not_billable_envelope() -> EvidenceEnvelopeV10 {
    let mut record = success_record_fixture("75c50000-0000-4000-8000-000000000008", START + 8_000);
    record.operation = RequestOperation::CountTokens;
    record.downstream_protocol = DownstreamProtocol::Gemini;
    let source = record
        .target
        .as_mut()
        .and_then(|target| target.source.as_mut())
        .unwrap();
    source.upstream_protocol = UpstreamProtocol::Gemini;
    source.profile_type = UpstreamProfileType::Gemini;
    envelope(record)
}

fn scope() -> CostAnalysisScopeRequest {
    CostAnalysisScopeRequest {
        range: CostAnalysisTimeRange::try_new(START, END).unwrap(),
        timezone: Some("UTC".into()),
        filters: CostAnalysisFilter::default(),
    }
}

async fn query(service: &CostAnalysisService) -> super::CostAnalysisQueryResponse {
    service
        .query(
            CostAnalysisQueryRequest {
                scope: scope(),
                interval: CostAnalysisInterval::Minute,
                top_n: 5,
            },
            super::CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await
        .unwrap()
}

async fn manager_post(
    app_state: &Arc<AppState>,
    access_token: &str,
    path: &str,
    body: Value,
) -> Response {
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {access_token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_215))));
    create_manager_router(
        Arc::clone(app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(app_state))
    .oneshot(request)
    .await
    .unwrap()
}

fn manual_revision(source: &crate::database::cost_fact::PersistedCostFact) -> CostFactDraft {
    CostFactDraft::try_new(
        RatingTrigger::ManualRerate,
        Some("end-to-end rerate".into()),
        source.fact.status(),
        source.fact.context().cloned(),
        source.fact.calculated().cloned(),
        source.fact.known_subtotal().cloned(),
        source.fact.lines().to_vec(),
        source.fact.issues().to_vec(),
        RatingFingerprint::from_bytes([0x75; 32]),
    )
    .unwrap()
}

#[tokio::test]
async fn sqlite_evidence_query_repair_export_and_unavailable_contract_is_end_to_end() {
    let database = TestDatabase::new_sqlite_default("r75-cost-analysis-end-to-end.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let protocol_envelopes = [
        protocol_envelope(
            1,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Openai,
            UpstreamProfileType::Openai,
            false,
        ),
        protocol_envelope(
            2,
            DownstreamProtocol::Responses,
            UpstreamProtocol::Responses,
            UpstreamProfileType::Responses,
            true,
        ),
        protocol_envelope(
            3,
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Anthropic,
            UpstreamProfileType::Anthropic,
            false,
        ),
        protocol_envelope(
            4,
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Gemini,
            UpstreamProfileType::Gemini,
            true,
        ),
    ];
    let duplicate = protocol_envelopes[0].clone();
    for envelope in protocol_envelopes.into_iter().chain([
        error_envelope(),
        cancelled_envelope(),
        envelope(parse_error_record_fixture(
            "75c50000-0000-4000-8000-000000000007",
            START + 7_000,
        )),
        not_billable_envelope(),
    ]) {
        assert!(
            app_state
                .evidence_writer
                .admit_envelope(envelope)
                .await
                .accepted()
        );
        app_state.evidence_writer.flush().await.unwrap();
    }
    assert!(
        app_state
            .evidence_writer
            .admit_envelope(duplicate)
            .await
            .accepted()
    );
    app_state.evidence_writer.flush().await.unwrap();
    let writer = app_state.evidence_writer.snapshot();
    assert_eq!(writer.inserted, 8);
    assert_eq!(writer.already_persisted, 1);
    assert_eq!(writer.notification_completed, 8);

    let initial = query(&app_state.cost_analysis).await;
    assert_eq!(initial.request_coverage.total_request_count, 8);
    assert_eq!(
        initial.request_coverage.dispatched_billable_request_count,
        6
    );
    assert_eq!(initial.request_coverage.non_billable_request_count, 1);
    assert_eq!(initial.request_coverage.not_dispatched_request_count, 1);
    assert_eq!(initial.rating_coverage.unrated_request_count, 6);
    assert_eq!(
        initial
            .rating_coverage
            .rating_evidence_missing_request_count,
        0
    );

    let delayed_facts_record =
        success_record_fixture("75c50000-0000-4000-8000-000000000009", START + 9_000);
    let delayed_facts = envelope(delayed_facts_record.clone());
    let delayed_row = RequestRecordRepository::insert_record_without_receipt_for_test(
        &database,
        &delayed_facts_record,
    )
    .await
    .unwrap();
    let delayed_record_id = delayed_row.record_id();
    app_state
        .cost_analysis
        .refresh_request(delayed_record_id)
        .await
        .unwrap();
    let missing = query(&app_state.cost_analysis).await;
    assert_eq!(missing.request_coverage.total_request_count, 9);
    assert_eq!(
        missing
            .rating_coverage
            .rating_evidence_missing_request_count,
        1
    );
    for code in [
        CostAnalysisGapCode::RatingEvidenceMissing,
        CostAnalysisGapCode::UsageEvidenceMissing,
    ] {
        assert_eq!(
            missing
                .gaps
                .iter()
                .find(|gap| gap.code == code)
                .unwrap()
                .request_count,
            1
        );
    }

    UsageFactRepository::insert(
        &database,
        delayed_record_id,
        delayed_facts.usage_fact().unwrap(),
    )
    .await
    .unwrap();
    CostFactRepository::append_initial(
        &database,
        delayed_record_id,
        delayed_facts.initial_cost_fact().unwrap(),
    )
    .await
    .unwrap();
    ReportedCostEvidenceRepository::insert_once(
        &database,
        delayed_record_id,
        delayed_facts.reported_cost_evidence().unwrap(),
    )
    .await
    .unwrap();
    app_state
        .cost_analysis
        .refresh_request(delayed_record_id)
        .await
        .unwrap();
    let facts_repaired = query(&app_state.cost_analysis).await;
    assert_eq!(facts_repaired.request_coverage.total_request_count, 9);
    assert_eq!(
        facts_repaired
            .rating_coverage
            .rating_evidence_missing_request_count,
        0
    );
    assert!(facts_repaired.gaps.iter().all(|gap| !matches!(
        gap.code,
        CostAnalysisGapCode::RatingEvidenceMissing | CostAnalysisGapCode::UsageEvidenceMissing
    )));

    let rerated_request = RequestRecordRepository::get_by_request_id(
        &database,
        "75c50000-0000-4000-8000-000000000001",
    )
    .await
    .unwrap();
    let history = CostFactRepository::load_history(&database, rerated_request.record_id())
        .await
        .unwrap();
    let appended = CostFactRepository::append_manual(
        &database,
        rerated_request.record_id(),
        &manual_revision(history.last().unwrap()),
    )
    .await
    .unwrap();
    assert!(appended.created);
    assert_eq!(appended.aggregate.revision, 2);
    app_state
        .cost_analysis
        .refresh_request(rerated_request.record_id())
        .await
        .unwrap();
    assert_eq!(
        query(&app_state.cost_analysis)
            .await
            .request_coverage
            .total_request_count,
        9
    );
    assert_eq!(
        CostAnalysisRepository::load_projection(
            &database,
            rerated_request.record_id(),
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .unwrap()
        .parent
        .source_cost_fact_revision,
        2
    );

    let delayed_projection = envelope(success_record_fixture(
        "75c50000-0000-4000-8000-000000000010",
        START + 10_000,
    ));
    assert!(matches!(
        RequestRecordRepository::persist_envelope(&database, &delayed_projection)
            .await
            .unwrap(),
        PersistOutcome::Inserted { .. }
    ));
    let restarted = CostAnalysisService::new(database.runtime(), CostAnalysisConfig::default());
    assert_eq!(
        query(&restarted).await.request_coverage.total_request_count,
        9
    );
    let reconciliation_request = CostAnalysisReconciliationRequest {
        range: CostAnalysisTimeRange::try_new(START, END).unwrap(),
        limit: 100,
    };
    let preview = restarted
        .preview_reconciliation(reconciliation_request.clone())
        .await
        .unwrap();
    assert_eq!(preview.counts.missing_projection, 1);
    assert_eq!(preview.counts.repaired, 0);
    let repaired = restarted
        .run_reconciliation(reconciliation_request)
        .await
        .unwrap();
    assert_eq!(repaired.counts.repaired, 1);
    assert_eq!(
        query(&restarted).await.request_coverage.total_request_count,
        10
    );

    let tokens = app_state
        .admin
        .auth
        .bootstrap("r75 end to end manager password")
        .await
        .unwrap();
    let query_response = manager_post(
        &app_state,
        &tokens.access_token,
        "/manager/api/cost-analysis/query",
        json!({"scope": scope(), "interval": "MINUTE", "top_n": 5}),
    )
    .await;
    assert_eq!(query_response.status(), StatusCode::OK);
    assert_eq!(
        query_response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let query_body: Value = serde_json::from_slice(
        &to_bytes(query_response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        query_body["data"]["request_coverage"]["total_request_count"],
        10
    );

    let export_preview = restarted
        .export_preview(
            CostAnalysisExportPreviewRequest { scope: scope() },
            super::CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(export_preview.exact_row_count, 10);
    let export_response = manager_post(
        &app_state,
        &tokens.access_token,
        "/manager/api/cost-analysis/export",
        serde_json::to_value(CostAnalysisExportRequest {
            scope: scope(),
            filter_fingerprint: export_preview.filter_fingerprint,
        })
        .unwrap(),
    )
    .await;
    assert_eq!(export_response.status(), StatusCode::OK);
    assert_eq!(
        export_response
            .headers()
            .get(header::CACHE_CONTROL)
            .unwrap(),
        "no-store"
    );
    let csv = to_bytes(export_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let mut reader = csv::Reader::from_reader(csv.as_ref());
    assert_eq!(
        reader
            .records()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .len(),
        10
    );

    let current = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
        .await
        .unwrap();
    let mut rebuilding = current.clone();
    rebuilding.active_epoch += 1;
    rebuilding.mode = "REBUILDING".into();
    rebuilding.updated_at = current.updated_at.saturating_add(1);
    rebuilding.last_rebuild_started_at = Some(Utc::now().timestamp_millis().max(0));
    assert!(
        CostAnalysisRepository::begin_rebuild(
            &database,
            &current,
            &rebuilding,
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
    );
    assert_eq!(
        restarted
            .query(
                CostAnalysisQueryRequest {
                    scope: scope(),
                    interval: CostAnalysisInterval::Minute,
                    top_n: 5,
                },
                super::CostAnalysisTimezone::parse("UTC").unwrap(),
            )
            .await,
        Err(CostAnalysisError::ProjectionUnavailable)
    );
    let unavailable = manager_post(
        &app_state,
        &tokens.access_token,
        "/manager/api/cost-analysis/query",
        json!({"scope": scope(), "interval": "MINUTE", "top_n": 5}),
    )
    .await;
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        unavailable.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let unavailable_body: Value =
        serde_json::from_slice(&to_bytes(unavailable.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(unavailable_body["code"], 1518);
    assert_eq!(
        unavailable_body["msg"],
        "COST_ANALYSIS_PROJECTION_UNAVAILABLE"
    );

    app_state.shutdown_persistence().await;
}
