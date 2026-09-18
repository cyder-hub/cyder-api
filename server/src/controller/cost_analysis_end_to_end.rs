use cyder_domain::request_evidence::{ErrorFacts, TerminalOutcome};
use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use tower::ServiceExt;

use {
    crate::config::{ClientIdentityConfig, CostAnalysisConfig},
    crate::ingress::client_identity::ClientIdentityResolver,
    crate::service::app_state::{AppState, create_test_app_state},
    cyder_database::{
        TestDatabase,
        cost_analysis::CostAnalysisRepository,
        cost_fact::CostFactRepository,
        request_record::{
            PersistOutcome, RequestRecordRepository, parse_error_record_fixture,
            success_record_fixture, terminal_envelope_fixture,
        },
        runtime::DatabaseWorkload,
        usage_fact::UsageFactRepository,
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestStreamMode, ResponseVisibility, UpstreamOutcome,
    },
    cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelType, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
        },
        provider::ProviderCredentialSummary,
        request_evidence::{
            ChannelApiSelectionReason, EvidenceEnvelopeV15, LogicalModelSnapshot, RequestRecord,
            SelectedChannelApiSnapshot,
        },
    },
};

use crate::service::cost_analysis::{
    CostAnalysisError, CostAnalysisExportPreviewRequest, CostAnalysisExportRequest,
    CostAnalysisFacetsRequest, CostAnalysisGapCode, CostAnalysisInterval, CostAnalysisQueryRequest,
    CostAnalysisQueryResponse, CostAnalysisReconciliationRequest, CostAnalysisRequestsRequest,
    CostAnalysisScopeRequest, CostAnalysisService, CostAnalysisTimezone,
};
use cyder_domain::cost::analysis::{CostAnalysisFilter, CostAnalysisTimeRange};

use super::create_manager_router;

const START: i64 = 1_700_500_000_000;
const END: i64 = START + 60_000;

fn envelope(record: RequestRecord) -> EvidenceEnvelopeV15 {
    terminal_envelope_fixture(record)
        .expect("end-to-end request facts should form a valid V15 envelope")
}

fn credential_summary(selected: &SelectedChannelApiSnapshot) -> Option<ProviderCredentialSummary> {
    selected
        .provider_credential()
        .map(|credential| ProviderCredentialSummary {
            id: credential.id(),
            provider_id: selected.identity().provider_id(),
            credential_form: credential.credential_form(),
            description: None,
            key_prefix: credential.key_prefix().to_string(),
            key_last4: credential.key_last4().to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        })
}

fn reselect_for_cross_protocol(input: &mut cyder_domain::request_evidence::RequestRecordInput) {
    let target = input.target.as_mut().unwrap();
    let selected = target.channel_api.as_ref().unwrap();
    let credential = credential_summary(selected);
    target.channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            selected.identity(),
            ChannelApiSelectionReason::LowestLoss,
            credential.as_ref(),
            selected.request_patch().cloned(),
        )
        .unwrap(),
    );
}

fn protocol_envelope(
    ordinal: u8,
    downstream: DownstreamProtocol,
    streaming: bool,
    patch_identity: Option<(i64, i64)>,
) -> EvidenceEnvelopeV15 {
    let request_id = format!("75c50000-0000-4000-8000-{ordinal:012x}");
    let mut record = success_record_fixture(&request_id, START + i64::from(ordinal) * 1_000)
        .into_input_for_test();
    record.downstream_protocol = downstream;
    let route = match downstream {
        DownstreamProtocol::Openai => "/ai/openai/v1/chat/completions",
        DownstreamProtocol::Responses => "/ai/responses/v1/responses",
        DownstreamProtocol::Anthropic => "/ai/anthropic/v1/messages",
        DownstreamProtocol::Gemini => "/ai/gemini/v1beta/models/gateway-model:generateContent",
    };
    record.downstream_request_url = cyder_domain::request_evidence::normalize_url(route);
    if downstream != DownstreamProtocol::Openai {
        reselect_for_cross_protocol(&mut record);
    }
    if streaming {
        record.stream_mode = RequestStreamMode::Streaming;
        record.actual_response_mode = ActualResponseMode::Streaming;
    }
    if ordinal == 1 {
        let (patch_variant_id, patch_version_id) =
            patch_identity.expect("logical suffix fixture should provide persisted Patch identity");
        record.requested_model_name = Some("historical-logical-fast".into());
        record.base_requested_model_name = Some("historical-logical".into());
        record.resolved_patch_suffix = Some("fast".into());
        record.logical_model = Some(
            LogicalModelSnapshot::try_new(54_077, 54_078, "historical-logical".into(), 4).unwrap(),
        );
        let target = record.target.as_mut().expect("fixture target should exist");
        let selected = target
            .channel_api
            .as_ref()
            .expect("fixture selected Channel API should exist");
        let identity = selected.identity();
        let credential = credential_summary(selected);
        let selection_reason = selected.selection_reason();
        let variant = cyder_domain::request_patch::CatalogRequestPatchVariant {
            id: patch_variant_id,
            version_id: patch_version_id,
            provider_id: identity.provider_id(),
            request_contract: identity.request_contract(),
            model_id: Some(identity.model_id()),
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![cyder_domain::request_patch::CatalogRequestPatchRule {
                variant_id: patch_variant_id,
                version_id: patch_version_id,
                ordinal: 0,
                placement: cyder_domain::enums::RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: cyder_domain::enums::RequestPatchOperation::Set,
                value_json: Some("0.5".to_string()),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        };
        let evaluation = cyder_domain::request_patch::evaluate_request_patch_variants_for_channel(
            &[variant],
            identity.provider_id(),
            identity.api().channel_type,
            identity.request_contract(),
            Some(identity.model_id()),
            Some("fast"),
        );
        let patch = cyder_domain::request_evidence::FrozenRequestPatchSnapshot::capture(
            identity,
            &evaluation,
        )
        .expect("suffix fixture Patch snapshot should be valid");
        target.channel_api = Some(
            SelectedChannelApiSnapshot::try_new(
                identity,
                selection_reason,
                credential.as_ref(),
                Some(patch),
            )
            .expect("suffix fixture selected Channel API should be valid"),
        );
    }
    envelope(RequestRecord::try_new(record).unwrap())
}

fn error_envelope() -> EvidenceEnvelopeV15 {
    let mut record = success_record_fixture("75c50000-0000-4000-8000-000000000005", START + 5_000)
        .into_input_for_test();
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
    envelope(RequestRecord::try_new(record).unwrap())
}

fn cancelled_envelope() -> EvidenceEnvelopeV15 {
    let mut record = success_record_fixture("75c50000-0000-4000-8000-000000000006", START + 6_000)
        .into_input_for_test();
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
    envelope(RequestRecord::try_new(record).unwrap())
}

fn not_billable_envelope() -> EvidenceEnvelopeV15 {
    let mut record = success_record_fixture("75c50000-0000-4000-8000-000000000008", START + 8_000)
        .into_input_for_test();
    record.operation = RequestOperation::CountTokens;
    record.downstream_protocol = DownstreamProtocol::Gemini;
    record.downstream_request_url = cyder_domain::request_evidence::normalize_url(
        "/ai/gemini/v1beta/models/gateway-model:countTokens",
    );
    let target = record.target.as_mut().unwrap();
    target.provider = cyder_domain::request_evidence::ProviderSnapshot {
        id: 211,
        version_id: 212,
        provider_key: "gemini-provider-key".to_string(),
        name: "Gemini Provider".to_string(),
    };
    target.model = cyder_domain::request_evidence::ModelSnapshot {
        id: 311,
        version_id: 312,
        name: "gemini-model".to_string(),
        real_model_name: "gemini-upstream-model".to_string(),
        model_kind: cyder_domain::enums::ModelKind::Chat,
    };
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 211,
        provider_version_id: 212,
        model_id: 311,
        model_version_id: 312,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::CountTokens,
        },
        request_contract: ApiRequestContractId::GeminiCountTokens,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    target.channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::ProtocolMatch,
            Some(&ProviderCredentialSummary {
                id: 511,
                provider_id: 211,
                credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
                description: None,
                key_prefix: "sk-gemini".to_string(),
                key_last4: "mini".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
            }),
            None,
        )
        .unwrap(),
    );
    envelope(RequestRecord::try_new(record).unwrap())
}

fn scope() -> CostAnalysisScopeRequest {
    CostAnalysisScopeRequest {
        range: CostAnalysisTimeRange::try_new(START, END).unwrap(),
        timezone: Some("UTC".into()),
        filters: CostAnalysisFilter::default(),
    }
}

async fn query(service: &CostAnalysisService) -> CostAnalysisQueryResponse {
    service
        .query(
            CostAnalysisQueryRequest {
                scope: scope(),
                interval: CostAnalysisInterval::Minute,
                top_n: 5,
            },
            CostAnalysisTimezone::parse("UTC").unwrap(),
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

#[tokio::test]
async fn r54_cost_analysis_sqlite_evidence_query_export_is_end_to_end() {
    let database = TestDatabase::new_sqlite_default("r75-cost-analysis-end-to-end.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    database
        .execute_sqlite_batch(
            r#"BEGIN;
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind,
                description, revision, deleted_at, created_at, updated_at
             ) VALUES (54077, 54078, 'historical-logical', 'CHAT', NULL, 0, 2, 1, 2);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name,
                target_model_id, is_enabled, created_at
             ) VALUES (54078, 54077, 4, 'historical-logical', 301, TRUE, 1);
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES (211, 212, 'gemini-provider-key', 'Gemini Provider', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, channel_type, config_structure_version,
                config_json, created_at
             ) VALUES (
                212, 211, 1, 'Gemini Provider', TRUE, 'QUEUE', 'GEMINI', 1,
                json_object('base_url_override', NULL, 'use_proxy', json('false')), 1
             );
             INSERT INTO provider_credential (
                id, provider_id, credential_form, description, key_prefix, key_last4,
                secret_ciphertext, secret_nonce, secret_format_version,
                secret_key_fingerprint, secret_hmac, is_enabled, deleted_at,
                created_at, updated_at
             ) VALUES (
                511, 211, 'API_KEY', NULL, 'sk-gemini', 'mini', X'01020304',
                X'01020304', 1,
                'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
                'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee',
                TRUE, NULL, 1, 1
             );
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES (311, 211, 312, 'gemini-model', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name,
                upstream_model_name, is_enabled, direct_access_enabled, created_at
             ) VALUES (312, 311, 211, 1, 'gemini-model', 'gemini-upstream-model', TRUE, TRUE, 1);
             COMMIT;"#,
        )
        .await
        .expect("historical Logical Model identity should seed");
    let persisted_patch = cyder_database::request_patch::RequestPatchVariantRepository::create(
        &database,
        &cyder_domain::request_patch::RequestPatchVariantInput {
            provider_id: 201,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: Some(301),
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![cyder_domain::request_patch::RequestPatchRuleInput {
                placement: cyder_domain::enums::RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: cyder_domain::enums::RequestPatchOperation::Set,
                value_json: Some(Some(json!(0.5))),
                description: None,
            }],
        },
    )
    .await
    .expect("historical suffix Patch identity should seed");
    let patch_identity = (
        persisted_patch.variant.id,
        persisted_patch.variant.current_version_id,
    );
    let app_state = create_test_app_state(database.clone()).await;
    app_state
        .cost_analysis()
        .rebuild_to_completion_for_test()
        .await
        .expect("end-to-end fixture must explicitly rebuild the V2 projection");
    let protocol_envelopes = [
        protocol_envelope(1, DownstreamProtocol::Openai, false, Some(patch_identity)),
        protocol_envelope(2, DownstreamProtocol::Responses, true, None),
        protocol_envelope(3, DownstreamProtocol::Anthropic, false, None),
        protocol_envelope(4, DownstreamProtocol::Gemini, true, None),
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
                .evidence_writer()
                .admit_envelope(envelope)
                .await
                .accepted()
        );
        app_state.evidence_writer().flush().await.unwrap();
    }
    assert!(
        app_state
            .evidence_writer()
            .admit_envelope(duplicate)
            .await
            .accepted()
    );
    app_state.evidence_writer().flush().await.unwrap();
    let writer = app_state.evidence_writer().snapshot();
    assert_eq!(writer.inserted, 8, "{writer:?}");
    assert_eq!(writer.already_persisted, 1);
    assert_eq!(writer.notification_completed, 8);

    let projection_preview = app_state
        .cost_analysis()
        .preview_reconciliation(CostAnalysisReconciliationRequest {
            range: CostAnalysisTimeRange::try_new(START, END).unwrap(),
            limit: 32,
        })
        .await
        .unwrap();
    assert_eq!(
        projection_preview.counts.pending, 0,
        "writer sink should project every committed request: {projection_preview:?}"
    );
    let initial = query(&app_state.cost_analysis()).await;
    assert_eq!(initial.request_coverage.total_request_count, 8);
    assert_eq!(
        initial.request_coverage.dispatched_billable_request_count,
        0
    );
    assert_eq!(initial.request_coverage.non_billable_request_count, 7);
    assert_eq!(initial.request_coverage.not_dispatched_request_count, 1);
    assert_eq!(initial.rating_coverage.unrated_request_count, 0);
    assert_eq!(
        initial
            .rating_coverage
            .rating_evidence_missing_request_count,
        0
    );
    let facets = app_state
        .cost_analysis()
        .facets(
            CostAnalysisFacetsRequest { scope: scope() },
            CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await
        .unwrap();
    assert!(!facets.facets.providers.is_empty());
    assert_eq!(facets.facets.logical_models.len(), 1);
    assert_eq!(facets.facets.logical_models[0].id, 54_077);
    assert_eq!(
        facets.facets.logical_models[0].snapshot_label,
        "historical-logical"
    );
    assert!(!facets.facets.logical_models[0].exists);
    assert_eq!(facets.facets.logical_models[0].request_count, 1);

    let mut logical_scope = scope();
    logical_scope.filters.logical_model_id = Some(54_077);
    let logical_requests = app_state
        .cost_analysis()
        .requests(
            CostAnalysisRequestsRequest {
                scope: logical_scope.clone(),
                cursor: None,
                limit: Some(10),
            },
            CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logical_requests.items.len(), 1);
    let logical_request = &logical_requests.items[0];
    assert_eq!(
        logical_request.requested_model.full_name.as_deref(),
        Some("historical-logical-fast")
    );
    assert_eq!(
        logical_request.requested_model.suffix.as_deref(),
        Some("fast")
    );
    assert_eq!(logical_request.logical_model.as_ref().unwrap().id, 54_077);
    assert!(!logical_request.logical_model.as_ref().unwrap().exists);
    logical_scope.filters.provider_id = logical_request.provider_id;
    assert!(
        UsageFactRepository::load_for_request_record(&database, logical_request.request_record_id,)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        CostFactRepository::load(&database, logical_request.request_record_id)
            .await
            .unwrap()
            .is_some()
    );
    let logical_query = app_state
        .cost_analysis()
        .query(
            CostAnalysisQueryRequest {
                scope: logical_scope,
                interval: CostAnalysisInterval::Minute,
                top_n: 5,
            },
            CostAnalysisTimezone::parse("UTC").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logical_query.request_coverage.total_request_count, 1);

    let delayed_facts_record =
        success_record_fixture("75c50000-0000-4000-8000-000000000009", START + 9_000);
    let delayed_facts = envelope(delayed_facts_record.clone());
    let delayed_record_id = RequestRecordRepository::insert_record_without_child_facts_for_test(
        &database,
        &delayed_facts_record,
    )
    .await
    .unwrap()
    .record_id;
    let delayed_repair = app_state
        .cost_analysis()
        .run_reconciliation(CostAnalysisReconciliationRequest {
            range: CostAnalysisTimeRange::try_new(START, END).unwrap(),
            limit: 32,
        })
        .await
        .unwrap();
    assert_eq!(delayed_repair.counts.repaired, 1);
    let missing = query(&app_state.cost_analysis()).await;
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
    CostFactRepository::insert_once(
        &database,
        delayed_record_id,
        delayed_facts.initial_cost_fact().unwrap(),
    )
    .await
    .unwrap();
    let facts_repair = app_state
        .cost_analysis()
        .run_reconciliation(CostAnalysisReconciliationRequest {
            range: CostAnalysisTimeRange::try_new(START, END).unwrap(),
            limit: 32,
        })
        .await
        .unwrap();
    assert_eq!(facts_repair.counts.repaired, 1);
    let facts_repaired = query(&app_state.cost_analysis()).await;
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
        .admin()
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
            CostAnalysisTimezone::parse("UTC").unwrap(),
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
    let headers = reader.headers().unwrap().clone();
    let records = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(records.len(), 10);
    let column = |name: &str| headers.iter().position(|header| header == name).unwrap();
    let logical_csv = records
        .iter()
        .find(|record| {
            record.get(column("request_id")) == Some("75c50000-0000-4000-8000-000000000001")
        })
        .unwrap();
    assert_eq!(
        logical_csv.get(column("requested_model_namespace")),
        Some("LOGICAL")
    );
    assert_eq!(
        logical_csv.get(column("logical_model_bucket_kind")),
        Some("LOGICAL_MODEL")
    );
    assert_eq!(logical_csv.get(column("logical_model_id")), Some("54077"));
    assert_eq!(
        logical_csv.get(column("logical_model_public_name")),
        Some("historical-logical")
    );
    assert_eq!(
        logical_csv.get(column("logical_model_exists")),
        Some("false")
    );

    let current = CostAnalysisRepository::load_state(&database, DatabaseWorkload::Foreground)
        .await
        .unwrap();
    let mut rebuilding = current.clone();
    rebuilding.active_epoch += 1;
    rebuilding.mode = "REBUILDING".into();
    rebuilding.health = "DEGRADED".into();
    let rebuild_started_at = current.updated_at.saturating_add(1);
    rebuilding.updated_at = rebuild_started_at;
    rebuilding.last_rebuild_started_at = Some(rebuild_started_at);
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
                CostAnalysisTimezone::parse("UTC").unwrap(),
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
