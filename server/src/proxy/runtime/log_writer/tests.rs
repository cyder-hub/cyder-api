use cyder_domain::request_evidence::ApiKeySnapshot;
use std::{sync::Arc, time::Duration};

use axum::http::HeaderMap;
use tokio::sync::Notify;

use super::*;
use {
    crate::config::{DatabaseIoConfig, EvidenceWriterConfig},
    crate::proxy::request_context::ProxyRequestContext,
    crate::service::{
        app_state::create_test_app_state,
        cache::types::{CacheModel, CacheProvider, CacheUpstreamSource},
        request_evidence::{EvidenceWriter, RequestEvidenceStart},
    },
    cyder_database::{TestDatabase, error::PersistenceError, runtime::DatabaseWorkload},
    cyder_domain::cost::rating::{RatingContextSnapshot, RatingContextState},
    cyder_domain::enums::{
        Action, ModelKind, ProviderApiKeyMode, RequestOperation, RequestStreamMode,
        UpstreamProfileType, UpstreamProtocol,
    },
    cyder_domain::usage::{UsageDetail, UsageEvidenceSource, UsageMeter, UsageProducerProfile},
};

const API_KEY_ID: i64 = 42;

fn evidence_start(
    request_id: &str,
    operation: RequestOperation,
    stream_mode: RequestStreamMode,
) -> RequestEvidenceStart {
    RequestEvidenceStart {
        request_id: request_id.to_string(),
        observation: crate::logging::RequestObservationContext::for_test(request_id),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: API_KEY_ID,
            name: "governance test key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode,
        downstream_method: if operation == RequestOperation::ModelsList {
            "GET".to_string()
        } else {
            "POST".to_string()
        },
        downstream_request_url: normalize_url(if operation == RequestOperation::ModelsList {
            "/ai/openai/v1/models"
        } else {
            "/ai/openai/v1/chat/completions"
        }),
        received_at: Utc::now().timestamp_millis(),
        received_instant: std::time::Instant::now(),
    }
}

fn api_key() -> CacheApiKey {
    CacheApiKey {
        id: API_KEY_ID,
        api_key_hash: "hash".to_string(),
        key_prefix: "cyde".to_string(),
        key_last4: "last".to_string(),
        name: "governance test key".to_string(),
        description: None,
        default_action: Action::Allow,
        is_enabled: true,
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: vec![],
    }
}

async fn wait_for_writer_snapshot(
    writer: &EvidenceWriter,
    predicate: impl Fn(&cyder_domain::request_evidence::EvidenceWriterSnapshot) -> bool,
) {
    let result = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if predicate(&writer.snapshot()) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "writer snapshot condition should become true: {:?}",
        writer.snapshot()
    );
}

#[tokio::test]
async fn cancellation_during_evidence_admission_still_records_token_governance() {
    let database = TestDatabase::new_sqlite(
        "log-writer-governance-cancellation.sqlite",
        1,
        DatabaseIoConfig {
            max_waiters: 8,
            queue_wait_timeout_seconds: 5,
            operation_deadline_seconds: 10,
            sqlite_busy_timeout_seconds: 1,
        },
    )
    .await;
    database
        .execute_sqlite_batch(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name,
                default_action, is_enabled, created_at, updated_at
             ) VALUES (
                42, 'governance-cancellation-hash', 'cyde', 'last',
                'governance test key', 'ALLOW', TRUE, 1, 1
             );",
        )
        .await
        .expect("governed API key fixture should seed");
    let initial_state = create_test_app_state(database.clone()).await;
    initial_state.evidence_writer().close_and_drain().await;

    let writer = Arc::new(EvidenceWriter::with_config_and_sink(
        database.runtime(),
        EvidenceWriterConfig {
            queue_capacity: 1,
            max_admission_waiters: 1,
            admission_wait_timeout_ms: 60_000,
            max_buffered_bytes: 1024 * 1024,
            ..EvidenceWriterConfig::default()
        },
        initial_state.test_persisted_sink().clone(),
    ));
    let mut owned_state = (*initial_state).clone();
    *owned_state.evidence_writer_mut_for_test() = Arc::clone(&writer);
    drop(initial_state);
    let app_state = Arc::new(owned_state);

    let database_started = Arc::new(Notify::new());
    let database_release = Arc::new(Notify::new());
    let database_holder = {
        let runtime = database.runtime();
        let started = Arc::clone(&database_started);
        let release = Arc::clone(&database_release);
        tokio::spawn(async move {
            runtime
                .run_test_operation(DatabaseWorkload::Foreground, move || {
                    Box::pin(async move {
                        started.notify_one();
                        release.notified().await;
                        Ok::<(), PersistenceError>(())
                    })
                })
                .await
        })
    };
    database_started.notified().await;

    let first = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        evidence_start(
            "10000000-0000-4000-8000-000000000001",
            RequestOperation::ModelsList,
            RequestStreamMode::NonStreaming,
        ),
    )
    .expect("first queue filler should construct");
    assert!(first.record_actual_response(
        cyder_domain::enums::ActualResponseMode::NonStreaming,
        Some(200),
    ));
    assert_eq!(
        first
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    wait_for_writer_snapshot(&writer, |snapshot| snapshot.in_flight == 1).await;

    let second = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        evidence_start(
            "10000000-0000-4000-8000-000000000002",
            RequestOperation::ModelsList,
            RequestStreamMode::NonStreaming,
        ),
    )
    .expect("second queue filler should construct");
    assert!(second.record_actual_response(
        cyder_domain::enums::ActualResponseMode::NonStreaming,
        Some(200),
    ));
    assert_eq!(
        second
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );

    let request_context = ProxyRequestContext::from_headers(&HeaderMap::new());
    let evidence = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        evidence_start(
            request_context.request_id.as_str(),
            RequestOperation::Generation,
            RequestStreamMode::NonStreaming,
        ),
    )
    .expect("request evidence should construct");
    assert!(request_context.attach_evidence(evidence.clone()));

    let source = Arc::new(CacheUpstreamSource {
        id: 3,
        profile_type: UpstreamProfileType::Openai,
        reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
        base_url: "https://example.com/v1".to_string(),
        use_proxy: false,
        chat_completions_enabled: Some(true),
        chat_completions_path_override: None,
        embeddings_enabled: None,
        embeddings_path_override: None,
        rerank_enabled: None,
        rerank_path_override: None,
        is_enabled: true,
        is_default: true,
    });
    let target = ExecutionTarget {
        provider: Arc::new(CacheProvider {
            id: 1,
            provider_key: "provider".to_string(),
            name: "Provider".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            is_enabled: true,
            upstream_sources: vec![source.as_ref().clone()],
        }),
        model: Arc::new(CacheModel {
            id: 2,
            provider_id: 1,
            model_name: "model".to_string(),
            real_model_name: Some("upstream-model".to_string()),
            model_kind: ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "ordered".to_string(),
            source_bindings: vec![],
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        }),
        upstream_source: source,
        downstream_protocol: DownstreamProtocol::Openai,
        upstream_protocol: UpstreamProtocol::Openai,
        selection_reason: SourceSelectionReason::ProtocolMatch,
        requested_patch_suffix: None,
    };
    let api_key = api_key();
    let mut evidence_context = new_request_evidence_context(RequestEvidenceContextInput {
        api_key: &api_key,
        target: &target,
        requested_model_name: "provider/model",
        base_requested_model_name: "provider/model",
        resolved_patch_suffix: None,
        request_context: &request_context,
        downstream_protocol: DownstreamProtocol::Openai,
        selection_reason: SourceSelectionReason::ProtocolMatch,
    });
    assert!(evidence.record_upstream_request(
        Some("POST".to_string()),
        normalize_url("https://example.com/v1/chat/completions"),
    ));
    assert!(evidence.record_upstream_status(200));
    assert!(evidence.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_after_ms: Some(0),
        ..RequestEvidenceTimingFacts::default()
    }));
    assert!(
        evidence.begin_reported_cost_observation(cyder_domain::enums::ReportedCostProfile::None,)
    );
    assert!(
        evidence.freeze_rating_context(Some(
            RatingContextSnapshot::try_new(
                Utc::now().timestamp_millis().max(0),
                target.provider.id,
                target.model.id,
                target.upstream_source.id,
                None,
                None,
                None,
                RatingContextState::MissingBinding,
            )
            .expect("dispatch RatingContext fixture"),
        ))
    );
    assert_eq!(
        evidence.begin_usage_observation(UsageProducerProfile::OpenAiGeneration, 0),
        Ok(true)
    );
    assert_eq!(
        evidence.observe_usage_meter(
            UsageMeter::TokenUncachedInput,
            10,
            UsageEvidenceSource::ProviderReported,
        ),
        Ok(true)
    );
    for meter in [UsageMeter::TokenCacheRead, UsageMeter::TokenOutput] {
        assert_eq!(
            evidence.observe_usage_meter(meter, 0, UsageEvidenceSource::ProviderReported),
            Ok(true)
        );
    }
    assert_eq!(
        evidence.observe_usage_meter(
            UsageMeter::ImageOutputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
        Ok(true)
    );
    assert_eq!(
        evidence.observe_usage_detail(
            UsageDetail::ReasoningOutputTokens,
            0,
            UsageEvidenceSource::ProviderReported,
        ),
        Ok(true)
    );
    assert!(evidence.record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Succeeded));
    finalize_non_streaming_evidence_context(
        &mut evidence_context,
        "https://example.com/v1/chat/completions",
        StatusCode::OK,
        Utc::now().timestamp_millis(),
        RequestEvidenceStatus::Success,
    );
    assert!(evidence.record_actual_response(
        cyder_domain::enums::ActualResponseMode::NonStreaming,
        Some(200),
    ));

    let completion = {
        let app_state = Arc::clone(&app_state);
        tokio::spawn(async move { record_completion(&app_state, evidence_context).await })
    };
    wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;
    assert!(evidence.is_terminal(), "evidence CAS should already be won");

    completion.abort();
    let _ = completion.await;
    database_release.notify_one();
    database_holder
        .await
        .expect("database holder should join")
        .expect("database holder should complete");
    app_state
        .infra()
        .drain_request_cleanup_tasks(Duration::from_secs(5))
        .await;

    let report = writer.close_and_drain().await;
    assert_eq!(
        report.inserted, 3,
        "supervised finalization must survive cancellation of the response owner"
    );
    assert_eq!(report.gaps, 0);

    let governance = app_state
        .api_key_governance()
        .get_api_key_governance_snapshot(API_KEY_ID)
        .await
        .expect("governance snapshot should load");
    assert_eq!(governance.daily_known_token_lower_bound, 10);
    assert_eq!(governance.monthly_known_token_lower_bound, 10);
}
