use cyder_domain::request_evidence::{ApiKeySnapshot, normalize_url};
use std::{sync::Arc, time::Duration};

use axum::http::HeaderMap;
use tokio::sync::Notify;

use super::*;
use {
    crate::config::{DatabaseIoConfig, EvidenceWriterConfig},
    crate::proxy::request_context::ProxyRequestContext,
    crate::service::{
        app_state::create_test_app_state,
        cache::types::{CacheModel, CacheProvider, CacheProviderKey},
        channel_planner::{ChannelPlanningInput, plan_channel_api},
        request_evidence::{EvidenceWriter, RequestEvidenceStart},
    },
    cyder_database::{TestDatabase, error::PersistenceError, runtime::DatabaseWorkload},
    cyder_domain::channel::{
        CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
        KnownApiRootConfig,
    },
    cyder_domain::enums::{
        Action, BillingMode, ModelKind, ProviderApiKeyMode, RequestOperation, RequestStreamMode,
    },
    cyder_domain::request_evidence::{
        BillingContextSnapshot, ModelSnapshot, ProviderSnapshot, SelectedChannelApiSnapshot,
    },
    cyder_domain::usage::{UsageDetail, UsageEvidenceSource, UsageMeter, UsageProducerProfile},
};

const API_KEY_ID: i64 = 101;
fn evidence_start(
    request_id: &str,
    operation: RequestOperation,
    stream_mode: RequestStreamMode,
    received_at: i64,
) -> RequestEvidenceStart {
    RequestEvidenceStart {
        request_id: request_id.to_string(),
        observation: crate::logging::RequestObservationContext::for_test(request_id),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: API_KEY_ID,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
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
        received_at,
        received_instant: std::time::Instant::now(),
    }
}

fn api_key() -> CacheApiKey {
    CacheApiKey {
        id: API_KEY_ID,
        version_id: 102,
        credential_id: 103,
        revision: 0,
        api_key_hash: "hash".to_string(),
        key_prefix: "cyde".to_string(),
        key_last4: "last".to_string(),
        name: "deleted-later-api-key".to_string(),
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
    let received_at = Utc::now().timestamp_millis();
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
    database.seed_terminal_evidence_identity_fixture().await;
    database
        .execute_batch(
            "INSERT INTO provider_credential(
                id,provider_id,credential_form,description,key_prefix,key_last4,
                secret_ciphertext,secret_nonce,secret_format_version,
                secret_key_fingerprint,secret_hmac,is_enabled,deleted_at,created_at,updated_at
             ) VALUES(
                30,201,'API_KEY',NULL,'test','test',X'01',X'02',1,
                'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
                'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd',
                TRUE,NULL,1,1
             )",
        )
        .await
        .expect("selected credential identity should seed");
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
            received_at,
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
            received_at,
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
            received_at,
        ),
    )
    .expect("request evidence should construct");
    assert!(request_context.attach_evidence(evidence.clone()));

    let provider = CacheProvider {
        id: 201,
        version_id: 202,
        provider_key: "provider".to_string(),
        name: "Provider".to_string(),
        provider_api_key_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::Openai,
            ),
            base_url_override: Some("https://example.com/v1".to_string()),
            use_proxy: false,
        }),
        is_enabled: true,
    };
    let model = CacheModel {
        id: 301,
        version_id: 302,
        provider_id: 201,
        model_name: "model".to_string(),
        real_model_name: Some("upstream-model".to_string()),
        model_kind: ModelKind::Chat,
        billing_mode: BillingMode::Free,
        rate_card_binding: None,
        is_enabled: true,
        is_direct_access_enabled: true,
    };
    let credentials = [CacheProviderKey {
        id: 501,
        provider_id: 201,
        credential_form: ChannelCredentialForm::ApiKey,
        key_prefix: "sk-test".to_string(),
        key_last4: "test".to_string(),
        secret_ciphertext: vec![1],
        secret_nonce: vec![2],
        secret_format_version: 1,
        secret_key_fingerprint: "f".repeat(64),
    }];
    let transform_context =
        cyder_transform::TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
    let request_body = serde_json::json!({
        "model": "model",
        "messages": [{"role": "user", "content": "hello"}]
    });
    let channel_api = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::Generation,
        request_body: Some(&request_body),
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &transform_context,
    })
    .expect("OpenAI Chat Completions API should plan");
    let target = ExecutionTarget::for_materializer_test(
        provider,
        model,
        DownstreamProtocol::Openai,
        channel_api,
    );
    assert!(evidence.record_target_identity(
        ProviderSnapshot {
            id: target.provider.id,
            version_id: target.provider.version_id,
            provider_key: target.provider.provider_key.clone(),
            name: target.provider.name.clone(),
        },
        ModelSnapshot {
            id: target.model.id,
            version_id: target.model.version_id,
            name: target.model.model_name.clone(),
            real_model_name: target.model.real_model_name.clone().unwrap(),
            model_kind: target.model.model_kind,
        },
    ));
    assert!(
        evidence.record_channel_api(
            SelectedChannelApiSnapshot::current_for_test(
                target.frozen_channel_api,
                cyder_domain::enums::DownstreamProtocol::Openai,
                Some(&target.selected_credential.evidence_summary()),
                target
                    .channel_api
                    .request_patch()
                    .map(|evaluation| {
                        cyder_domain::request_evidence::FrozenRequestPatchSnapshot::capture(
                            target.frozen_channel_api,
                            evaluation,
                        )
                    })
                    .transpose()
                    .expect("planned Patch snapshot should freeze")
            )
            .expect("selected API snapshot should be valid"),
        )
    );
    let api_key = api_key();
    let mut evidence_context = new_request_evidence_context(RequestEvidenceContextInput {
        api_key: &api_key,
        target: &target,
        requested_model_name: "provider/model",
        base_requested_model_name: "provider/model",
        resolved_patch_suffix: None,
        request_context: &request_context,
        downstream_protocol: DownstreamProtocol::Openai,
    });
    assert!(evidence.record_upstream_request(
        Some("POST".to_string()),
        normalize_url("https://example.com/v1/chat/completions"),
    ));
    assert!(evidence.record_upstream_status(200));
    let dispatched_at = received_at;
    assert!(evidence.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_at: Some(dispatched_at),
        upstream_request_sent_after_ms: Some(0),
        ..RequestEvidenceTimingFacts::default()
    }));
    assert!(
        evidence.freeze_billing_context(
            BillingContextSnapshot::try_new(dispatched_at, BillingMode::Free, None, None, None)
                .expect("free dispatch BillingContext fixture"),
        )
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
