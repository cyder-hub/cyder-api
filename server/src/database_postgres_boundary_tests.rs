use cyder_domain::request_evidence::{
    ApiKeySnapshot, ModelSnapshot, ProviderSnapshot, RequestRecord, RequestRecordId,
    RequestRecordInput, RequestTiming, RequestTimingInput, SelectedChannelApiSnapshot,
    TargetSnapshot, TerminalOutcome, UpstreamSnapshot, normalize_url,
};
use std::{env, sync::Arc, time::Duration};

use axum::http::HeaderMap;
use tokio::sync::Notify;

use cyder_database::DatabaseIoConfig;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, CHANNEL_RULES_VERSION,
        ChannelApiId, ChannelApiIdentity, ChannelConfig, ChannelCredentialForm, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput, KnownApiRootConfig,
    },
    request_evidence::FrozenRequestPatchSnapshot,
    request_patch::evaluate_request_patch_variants_for_channel,
};
use {
    crate::config::SecretEncryptionConfig,
    crate::proxy::{
        ApiKeyPosition, ProxyRequestContext, ResponseVisibility, admit_api_key_request,
        check_system_api_key,
    },
    crate::service::{
        app_state::create_test_app_state,
        secret_encryption::{SecretDomain, SensitiveSecret, prepare_secrets_before_startup},
    },
    cyder_database::{
        TestDatabase,
        api_key::CreateApiKeyPayload,
        metrics::count_ingested_request_record_markers,
        provider::BootstrapProviderInput,
        request_record::RequestRecordRepository,
        runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload},
    },
    cyder_domain::enums::{
        Action, ActualResponseMode, DownstreamProtocol, ModelKind, ProviderApiKeyMode,
        RequestOperation, RequestStreamMode,
    },
};

use cyder_database::error::PersistenceError;

const POSTGRES_BOUNDARY_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_BOUNDARY_DATABASE: &str = "cyder_schema_test";
const POSTGRES_BOUNDARY_USER: &str = "postgres";

fn boundary_config() -> DatabaseIoConfig {
    DatabaseIoConfig {
        max_waiters: 0,
        queue_wait_timeout_seconds: 1,
        operation_deadline_seconds: 1,
        sqlite_busy_timeout_seconds: 1,
    }
}

fn hold_operation(
    runtime: Arc<DatabaseRuntime>,
    started: Arc<Notify>,
    release: Arc<Notify>,
) -> tokio::task::JoinHandle<Result<(), PersistenceError>> {
    tokio::spawn(async move {
        runtime
            .run_test_operation(DatabaseWorkload::Foreground, move || {
                Box::pin(async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(())
                })
            })
            .await
    })
}

async fn wait_for_active(runtime: &DatabaseRuntime, expected: usize) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.snapshot().active != expected {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("PostgreSQL active operation count should converge");
}

#[tokio::test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 database"]
async fn r3_22_postgres_async_boundary() {
    let database_url = env::var(POSTGRES_BOUNDARY_URL_ENV).unwrap_or_else(|_| {
        panic!(
            "{POSTGRES_BOUNDARY_URL_ENV} must point to the dedicated PostgreSQL 17 boundary database"
        )
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_BOUNDARY_DATABASE,
        POSTGRES_BOUNDARY_USER,
    );
    assert!(version.starts_with("17"));

    let database =
        TestDatabase::new_postgres_with_config(&database_url, 2, boundary_config()).await;
    let runtime = database.runtime();
    assert_eq!(runtime.backend(), DatabaseBackendKind::Postgres);
    runtime
        .readiness_probe()
        .await
        .expect("PostgreSQL runtime should be ready after clean migrations");

    let mut upgrade_startup = database.startup_connection();
    let startup_secret_config: SecretEncryptionConfig = serde_yaml::from_str(
        "downstream_mode: one_time\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    )
    .expect("PostgreSQL boundary secret config should parse");
    let secret_summary =
        prepare_secrets_before_startup(&startup_secret_config, &mut upgrade_startup)
            .expect("PostgreSQL startup secret preparation should succeed");
    assert_eq!(secret_summary.downstream.total(), 0);
    assert_eq!(secret_summary.provider.total(), 0);
    drop(upgrade_startup);

    let release = Arc::new(Notify::new());
    let first_started = Arc::new(Notify::new());
    let first = hold_operation(
        Arc::clone(&runtime),
        Arc::clone(&first_started),
        Arc::clone(&release),
    );
    first_started.notified().await;
    let second_started = Arc::new(Notify::new());
    let second = hold_operation(
        Arc::clone(&runtime),
        Arc::clone(&second_started),
        Arc::clone(&release),
    );
    second_started.notified().await;
    wait_for_active(&runtime, 2).await;
    assert_eq!(
        runtime.readiness_probe().await,
        Err(PersistenceError::ReadinessUnavailable {
            backend: DatabaseBackendKind::Postgres,
        })
    );
    assert_eq!(
        runtime
            .run_test_operation(DatabaseWorkload::Foreground, || {
                Box::pin(async { Ok(()) })
            })
            .await,
        Err(PersistenceError::QueueFull {
            workload: DatabaseWorkload::Foreground,
        })
    );
    release.notify_waiters();
    first
        .await
        .expect("first saturation holder should join")
        .unwrap();
    second
        .await
        .expect("second saturation holder should join")
        .unwrap();
    wait_for_active(&runtime, 0).await;

    let app_state = create_test_app_state(database.clone()).await;
    let created_api_key = app_state
        .admin()
        .api_key
        .create_api_key(CreateApiKeyPayload {
            name: "r3.22-postgres-boundary".to_string(),
            description: Some("PostgreSQL async boundary smoke".to_string()),
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: Some(1),
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account:
                cyder_database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                    cyder_domain::credit::AccountCurrency::Cny,
                ),
        })
        .await
        .expect("Manager should create a PostgreSQL-backed API key");
    app_state.catalog().clear_cache().await;
    let authenticated = check_system_api_key(
        &app_state,
        &created_api_key.reveal.api_key,
        ApiKeyPosition::AuthorizationHeader,
    )
    .await
    .expect("Proxy cache miss should load the PostgreSQL-backed API key");
    let lease = admit_api_key_request(&app_state, &authenticated.api_key)
        .await
        .expect("first governed request should be admitted")
        .expect("configured concurrency should return a lease");
    assert!(
        admit_api_key_request(&app_state, &authenticated.api_key)
            .await
            .is_err(),
        "second concurrent request must fail closed"
    );
    drop(lease);

    let rotated = app_state
        .admin()
        .api_key
        .rotate_api_key(created_api_key.detail.id)
        .await
        .expect("Manager rotation transaction should commit");
    assert!(
        check_system_api_key(
            &app_state,
            &created_api_key.reveal.api_key,
            ApiKeyPosition::AuthorizationHeader,
        )
        .await
        .is_err(),
        "post-commit invalidation must evict the old API key hash"
    );
    let authenticated = check_system_api_key(
        &app_state,
        &rotated.api_key,
        ApiKeyPosition::AuthorizationHeader,
    )
    .await
    .expect("rotated API key should authenticate through PostgreSQL");

    let provider_id = runtime.id_generator().generate_id();
    let provider_api_key_id = runtime.id_generator().generate_id();
    let provider_secret = SensitiveSecret::new("sk-r3-22-postgres".to_string());
    let provider = cyder_database::provider::ProviderRepository::bootstrap(
        &runtime,
        &BootstrapProviderInput {
            provider_id,
            provider_key: "r3-22-postgres".to_string(),
            name: "R3.22 PostgreSQL".to_string(),
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://example.test/v1".to_string()),
                use_proxy: false,
            }),
            credential_form: ChannelCredentialForm::ApiKey,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential_id: provider_api_key_id,
            credential_description: Some("boundary key".to_string()),
            key_prefix: "sk-r".to_string(),
            key_last4: "gres".to_string(),
            encrypted_secret: app_state
                .secret_encryption()
                .encrypt_current(
                    SecretDomain::ProviderApiKey(provider_api_key_id),
                    &provider_secret,
                )
                .expect("provider secret should encrypt")
                .to_stored_envelope(),
            secret_hmac: app_state
                .secret_encryption()
                .provider_secret_fingerprint(provider_id, &provider_secret)
                .expect("provider secret should fingerprint")
                .as_str()
                .to_string(),
            model_name: "r3-22-model".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
        },
    )
    .await
    .expect("PostgreSQL provider bootstrap transaction should commit");
    app_state.catalog().clear_cache().await;
    let cached_provider = app_state
        .catalog()
        .get_provider_by_id(provider_id)
        .await
        .expect("provider cache load should succeed")
        .expect("provider should exist");
    let cached_model = app_state
        .catalog()
        .get_model_by_id(provider.created_model.id)
        .await
        .expect("model cache load should succeed")
        .expect("model should exist");
    assert_eq!(cached_provider.channel_type, ChannelType::Openai);

    let frozen_channel_api = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: cached_provider.id,
        provider_version_id: cached_provider.version_id,
        model_id: cached_model.id,
        model_version_id: cached_model.version_id,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .expect("PostgreSQL boundary channel identity should freeze");
    let frozen_patch = FrozenRequestPatchSnapshot::capture(
        frozen_channel_api,
        &evaluate_request_patch_variants_for_channel(
            &[],
            cached_provider.id,
            cached_provider.channel_type,
            ApiRequestContractId::ChatCompletions,
            Some(cached_model.id),
            None,
        ),
    )
    .expect("empty current Patch evaluation should freeze");
    let selected_channel_api = SelectedChannelApiSnapshot::current_for_test(
        frozen_channel_api,
        cyder_domain::enums::DownstreamProtocol::Openai,
        Some(&provider.created_credential),
        Some(frozen_patch),
    )
    .expect("PostgreSQL boundary selected API should freeze");

    let request_context = ProxyRequestContext::from_headers(&HeaderMap::new());
    let request_record = RequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_context.request_id.to_string())
            .expect("request id should be canonical"),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: authenticated.api_key.id,
            version_id: authenticated.api_key.version_id,
            credential_id: authenticated.api_key.credential_id,
            name: authenticated.api_key.name.clone(),
            key_prefix: authenticated.api_key.key_prefix.clone(),
            key_last4: authenticated.api_key.key_last4.clone(),
        },
        client_ip: None,
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
        requested_model_name: Some("r3-22-model".to_string()),
        base_requested_model_name: Some("r3-22-model".to_string()),
        resolved_patch_suffix: None,
        logical_model: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: cached_provider.id,
                version_id: cached_provider.version_id,
                provider_key: cached_provider.provider_key.clone(),
                name: cached_provider.name.clone(),
            },
            model: ModelSnapshot {
                id: cached_model.id,
                version_id: cached_model.version_id,
                name: cached_model.model_name.clone(),
                real_model_name: cached_model
                    .real_model_name
                    .clone()
                    .unwrap_or_else(|| cached_model.model_name.clone()),
                model_kind: cached_model.model_kind,
            },
            channel_api: Some(selected_channel_api),
        }),
        upstream: Some(UpstreamSnapshot {
            method: Some("POST".to_string()),
            request_url: normalize_url("https://example.test/v1/chat/completions"),
            http_status: Some(200),
        }),
        upstream_outcome: cyder_domain::enums::UpstreamOutcome::Succeeded,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at: request_context.received_at_ms,
            total_duration_ms: 10,
            upstream_request_sent_at: Some(request_context.received_at_ms + 1),
            upstream_request_sent_after_ms: Some(1),
            upstream_response_headers_after_ms: Some(2),
            upstream_first_body_chunk_after_ms: Some(3),
            first_response_body_after_ms: Some(4),
            first_token_after_ms: None,
            max_upstream_response_idle_ms: Some(1),
        })
        .expect("timing should be valid"),
    })
    .expect("PostgreSQL boundary RequestRecord should be valid");
    assert!(app_state.evidence_writer().submit(request_record));
    app_state.flush_request_records().await;
    let persisted =
        RequestRecordRepository::get_by_request_id(&runtime, request_context.request_id.as_str())
            .await
            .expect("PostgreSQL RequestRecord should persist");
    assert_eq!(persisted.request_id, request_context.request_id.as_str());
    assert_eq!(
        count_ingested_request_record_markers(&runtime)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        app_state
            .metrics()
            .count_pending_reconciliation(0, i64::MAX)
            .await
            .expect("PostgreSQL pending Metrics count should query"),
        0
    );

    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");
    app_state.shutdown_persistence().await;
    let shutdown = runtime.snapshot();
    assert!(shutdown.shutting_down);
    assert_eq!(shutdown.active, 0);
    assert_eq!(shutdown.waiting, 0);
}
