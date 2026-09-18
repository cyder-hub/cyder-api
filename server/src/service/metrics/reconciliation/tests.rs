use crate::config::MetricsConfig;
use crate::service::metrics::{MetricsError, MetricsService, types::MetricsReconciliationParams};
use cyder_database::{TestDatabase, request_record::RequestRecordRepository};
use cyder_domain::channel::{
    ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
    FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
};
use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode,
    RequestOperation, RequestRecordStatus, RequestStreamMode, ResponseVisibility,
};
use cyder_domain::request_evidence::{
    ApiKeySnapshot, ChannelApiSelectionReason, ErrorFacts, FrozenRequestPatchSnapshot,
    ModelSnapshot, ProviderSnapshot, RequestRecord, RequestRecordId, RequestRecordInput,
    RequestTiming, RequestTimingInput, SelectedChannelApiSnapshot, TargetSnapshot, TerminalOutcome,
    UpstreamSnapshot, normalize_url,
};
use cyder_domain::{
    provider::ProviderCredentialSummary, request_patch::evaluate_request_patch_variants_for_channel,
};

fn selected_api() -> SelectedChannelApiSnapshot {
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 201,
        provider_version_id: 202,
        model_id: 301,
        model_version_id: 302,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .expect("metrics fixture channel API should be valid");
    let patch = FrozenRequestPatchSnapshot::capture(
        identity,
        &evaluate_request_patch_variants_for_channel(
            &[],
            201,
            ChannelType::Openai,
            ApiRequestContractId::ChatCompletions,
            Some(301),
            None,
        ),
    )
    .expect("metrics fixture Patch should be executable");
    SelectedChannelApiSnapshot::try_new(
        identity,
        ChannelApiSelectionReason::ProtocolMatch,
        Some(&ProviderCredentialSummary {
            id: 501,
            provider_id: 201,
            credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
            description: None,
            key_prefix: "sk-test".to_string(),
            key_last4: "test".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        }),
        Some(patch),
    )
    .expect("metrics fixture selection should be valid")
}

fn request_record(
    request_id: &str,
    received_at: i64,
    status: RequestRecordStatus,
) -> RequestRecord {
    let outcome = match status {
        RequestRecordStatus::Success => {
            TerminalOutcome::success(ResponseVisibility::HeadersCommitted)
        }
        RequestRecordStatus::Error => TerminalOutcome::error(
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::UpstreamServiceError,
                502,
                None,
                None,
                "Upstream request failed.",
            )
            .expect("error facts should be valid"),
        )
        .expect("error outcome should be valid"),
        RequestRecordStatus::Cancelled => unreachable!("fixture does not need cancellation"),
    };
    RequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: None,
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::Streaming,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
        requested_model_name: Some("test-model".to_string()),
        base_requested_model_name: Some("test-model".to_string()),
        resolved_patch_suffix: None,
        logical_model: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: 201,
                version_id: 202,
                provider_key: "provider-key".to_string(),
                name: "deleted-later-provider".to_string(),
            },
            model: ModelSnapshot {
                id: 301,
                version_id: 302,
                name: "gateway-model".to_string(),
                real_model_name: "upstream-model".to_string(),
                model_kind: ModelKind::Chat,
            },
            channel_api: Some(selected_api()),
        }),
        upstream: Some(UpstreamSnapshot {
            method: Some("POST".to_string()),
            request_url: normalize_url("https://example.com/v1/chat/completions"),
            http_status: Some(if status == RequestRecordStatus::Success {
                201
            } else {
                500
            }),
        }),
        upstream_outcome: if status == RequestRecordStatus::Success {
            cyder_domain::enums::UpstreamOutcome::Succeeded
        } else {
            cyder_domain::enums::UpstreamOutcome::Failed
        },
        actual_response_mode: if status == RequestRecordStatus::Success {
            ActualResponseMode::Streaming
        } else {
            ActualResponseMode::NonStreaming
        },
        downstream_http_status: Some(if status == RequestRecordStatus::Success {
            201
        } else {
            502
        }),
        outcome,
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 100,
            upstream_request_sent_at: Some(received_at + 10),
            upstream_request_sent_after_ms: Some(10),
            upstream_response_headers_after_ms: Some(20),
            upstream_first_body_chunk_after_ms: Some(30),
            first_response_body_after_ms: Some(30),
            first_token_after_ms: Some(40),
            max_upstream_response_idle_ms: Some(10),
        })
        .expect("timing should be valid"),
    })
    .expect("RequestRecord should be valid")
}

fn models_list_record(request_id: &str, received_at: i64) -> RequestRecord {
    RequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: None,
        operation: RequestOperation::ModelsList,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "GET".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/models"),
        requested_model_name: None,
        base_requested_model_name: None,
        resolved_patch_suffix: None,
        logical_model: None,
        target: None,
        upstream: None,
        upstream_outcome: cyder_domain::enums::UpstreamOutcome::NotDispatched,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 25,
            upstream_request_sent_at: None,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("Models List timing should be valid"),
    })
    .expect("Models List RequestRecord should be valid")
}

fn pre_send_error_record(request_id: &str, received_at: i64) -> RequestRecord {
    RequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: None,
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
        requested_model_name: Some("test-model".to_string()),
        base_requested_model_name: Some("test-model".to_string()),
        resolved_patch_suffix: None,
        logical_model: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: 201,
                version_id: 202,
                provider_key: "provider-key".to_string(),
                name: "deleted-later-provider".to_string(),
            },
            model: ModelSnapshot {
                id: 301,
                version_id: 302,
                name: "gateway-model".to_string(),
                real_model_name: "upstream-model".to_string(),
                model_kind: ModelKind::Chat,
            },
            channel_api: None,
        }),
        upstream: None,
        upstream_outcome: cyder_domain::enums::UpstreamOutcome::NotDispatched,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(400),
        outcome: TerminalOutcome::error(
            ExecutionStage::Capability,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::UnsupportedCapabilityError,
                400,
                None,
                None,
                "The selected target does not support the requested capability.",
            )
            .expect("pre-send error facts should be valid"),
        )
        .expect("pre-send outcome should be valid"),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 40,
            upstream_request_sent_at: None,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("pre-send timing should be valid"),
    })
    .expect("pre-send RequestRecord should be valid")
}

#[tokio::test]
async fn reconciliation_rejects_missing_or_unbounded_range_shape() {
    let context = TestDatabase::new_sqlite_default("metrics-reconciliation-range.sqlite").await;
    context.seed_terminal_evidence_identity_fixture().await;
    let service = MetricsService::new(context.runtime(), MetricsConfig::default());
    let err = service
        .reconcile_request_records(MetricsReconciliationParams {
            start_time: 2,
            end_time: 1,
            limit: 10,
            dry_run: true,
        })
        .await
        .expect_err("invalid range should fail");

    match err {
        MetricsError::InvalidInput(Some(message)) => {
            assert!(message.contains("start_time must be before end_time"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn reconciliation_enforces_configured_batch_limit() {
    let context = TestDatabase::new_sqlite_default("metrics-reconciliation-limit.sqlite").await;
    context.seed_terminal_evidence_identity_fixture().await;
    let service = MetricsService::new(
        context.runtime(),
        MetricsConfig {
            reconciliation_batch_size: 5,
            ..MetricsConfig::default()
        },
    );
    let err = service
        .reconcile_request_records(MetricsReconciliationParams {
            start_time: 1,
            end_time: 2,
            limit: 6,
            dry_run: true,
        })
        .await
        .expect_err("oversized limit should fail");

    match err {
        MetricsError::InvalidInput(Some(message)) => {
            assert!(message.contains("limit must be between 1 and 5"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn async_ingestion_is_idempotent_and_reconciliation_closes_pending_gap() {
    let context = TestDatabase::new_sqlite_default("metrics-reconciliation-runtime.sqlite").await;
    context.seed_terminal_evidence_identity_fixture().await;
    let database = context.runtime();
    let service = MetricsService::new(database.clone(), MetricsConfig::default());
    let first = request_record(
        "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
        60_000,
        RequestRecordStatus::Success,
    );
    let first_row = RequestRecordRepository::insert(&database, &first)
        .await
        .expect("first RequestRecord should insert");
    let first_id = first_row.internal_record_id();

    let immediate = service
        .ingest_request_record_id(first_id)
        .await
        .expect("immediate ingestion should succeed");
    assert!(immediate.ingested);
    let duplicate = service
        .ingest_request_record_id(first_id)
        .await
        .expect("duplicate ingestion should succeed");
    assert!(!duplicate.ingested);
    assert!(duplicate.skipped_existing);

    let second = request_record(
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
        61_000,
        RequestRecordStatus::Error,
    );
    RequestRecordRepository::insert(&database, &second)
        .await
        .expect("second RequestRecord should insert");
    assert_eq!(
        service
            .count_pending_reconciliation(0, 120_000)
            .await
            .expect("pending count should load"),
        1
    );

    let preview = service
        .reconcile_request_records(MetricsReconciliationParams {
            start_time: 0,
            end_time: 120_000,
            limit: 10,
            dry_run: true,
        })
        .await
        .expect("reconciliation preview should succeed");
    assert_eq!(preview.scanned, 1);
    assert_eq!(preview.skipped, 1);

    let reconciled = service
        .reconcile_request_records(MetricsReconciliationParams {
            start_time: 0,
            end_time: 120_000,
            limit: 10,
            dry_run: false,
        })
        .await
        .expect("reconciliation should succeed");
    assert_eq!(reconciled.scanned, 1);
    assert_eq!(reconciled.ingested, 1);
    assert_eq!(reconciled.failed, 0);
    assert_eq!(
        service
            .count_pending_reconciliation(0, 120_000)
            .await
            .expect("pending count should load"),
        0
    );

    let global = service
        .query_request_window_metrics(0, 120_000, Some("GLOBAL"), Some("global"))
        .await
        .expect("global request metrics should load");
    assert_eq!(global.len(), 1);
    assert_eq!(global[0].request_count, 2);
    assert_eq!(global[0].success_count, 1);
    assert_eq!(global[0].error_count, 1);
    assert_eq!(global[0].usage.usage_fact_count, 2);
    assert_eq!(global[0].usage.token_usage_gap_count, 2);
    assert_eq!(global[0].total_latency_sum_ms, 200);
    assert_eq!(global[0].total_latency_count, 2);

    let provider_api = service
        .query_request_window_metrics(
            0,
            120_000,
            Some("PROVIDER_API"),
            Some("201:OPENAI:chat_completions"),
        )
        .await
        .expect("Provider/API execution metrics should load");
    assert_eq!(provider_api.len(), 1);
    assert_eq!(provider_api[0].request_count, 2);
    assert_eq!(provider_api[0].total_latency_sum_ms, 180);
    assert_eq!(provider_api[0].total_latency_count, 2);
    assert_eq!(provider_api[0].time_to_first_response_body_sum_ms, 40);
    assert_eq!(provider_api[0].time_to_first_response_body_count, 2);
    assert_eq!(provider_api[0].ttft_sum_ms, 60);
    assert_eq!(provider_api[0].ttft_count, 2);

    let provider_api_statuses = service
        .query_http_status_breakdown(0, 120_000, "PROVIDER_API", "201:OPENAI:chat_completions")
        .await
        .expect("Provider/API upstream HTTP statuses should load");
    assert_eq!(
        provider_api_statuses
            .into_iter()
            .map(|row| (row.status_code, row.count))
            .collect::<std::collections::BTreeMap<_, _>>(),
        std::collections::BTreeMap::from([(201, 1), (500, 1)])
    );
    let gateway_statuses = service
        .query_http_status_breakdown(0, 120_000, "GLOBAL", "global")
        .await
        .expect("gateway HTTP statuses should load");
    assert_eq!(
        gateway_statuses
            .into_iter()
            .map(|row| (row.status_code, row.count))
            .collect::<std::collections::BTreeMap<_, _>>(),
        std::collections::BTreeMap::from([(201, 1), (502, 1)])
    );
}

#[tokio::test]
async fn models_list_and_pre_send_failures_only_contribute_gateway_scopes() {
    let context = TestDatabase::new_sqlite_default("metrics-gateway-scope-boundary.sqlite").await;
    context.seed_terminal_evidence_identity_fixture().await;
    let database = context.runtime();
    let service = MetricsService::new(database.clone(), MetricsConfig::default());
    for record in [
        models_list_record("4f1cc9e5-12f7-45eb-a020-71a0b742fef4", 60_000),
        pre_send_error_record("5f1cc9e5-12f7-45eb-a020-71a0b742fef5", 61_000),
    ] {
        let row = RequestRecordRepository::insert(&database, &record)
            .await
            .expect("gateway-only RequestRecord should insert");
        service
            .ingest_request_record_id(row.internal_record_id())
            .await
            .expect("gateway-only RequestRecord should ingest");
    }

    let global = service
        .query_request_window_metrics(0, 120_000, Some("GLOBAL"), Some("global"))
        .await
        .expect("global metrics should load");
    assert_eq!(global.len(), 1);
    assert_eq!(global[0].request_count, 2);
    assert_eq!(global[0].success_count, 1);
    assert_eq!(global[0].error_count, 1);
    assert_eq!(global[0].total_latency_sum_ms, 65);
    assert_eq!(global[0].total_latency_count, 2);

    let api_key = service
        .query_request_window_metrics(0, 120_000, Some("API_KEY"), Some("101"))
        .await
        .expect("API key metrics should load");
    assert_eq!(api_key.len(), 1);
    assert_eq!(api_key[0].request_count, 2);
    for execution_scope in [
        "PROVIDER",
        "PROVIDER_API",
        "MODEL",
        "PROVIDER_CREDENTIAL",
        "PROVIDER_MODEL",
    ] {
        assert!(
            service
                .query_request_window_metrics(0, 120_000, Some(execution_scope), None)
                .await
                .expect("execution metrics should load")
                .is_empty(),
            "{execution_scope} must exclude Models List and pre-send failures"
        );
    }

    let statuses = service
        .query_http_status_breakdown(0, 120_000, "GLOBAL", "global")
        .await
        .expect("gateway HTTP statuses should load");
    assert_eq!(
        statuses
            .into_iter()
            .map(|row| (row.status_code, row.count))
            .collect::<std::collections::BTreeMap<_, _>>(),
        std::collections::BTreeMap::from([(200, 1), (400, 1)])
    );
}
