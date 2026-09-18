use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Query, State},
    routing::get,
};
use chrono::Utc;
use serde::Serialize;

use crate::controller::ManagerApiError;
use crate::service::admin::transform_diagnostics::{
    TransformProviderApiDiagnosticsSignal, TransformProviderApiDiagnosticsSnapshot,
};
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::service::metrics::provider_runtime::{
    ProviderRuntimeItem, ProviderRuntimeListParams, ProviderRuntimeSummary, matches_status_filter,
    search_matches, sort_provider_runtime_items,
};
use crate::utils::HttpResult;

#[derive(Debug, Serialize)]
struct ProviderRuntimeItemResponse {
    #[serde(flatten)]
    runtime: ProviderRuntimeItem,
    transform_diagnostics: TransformProviderApiDiagnosticsSignal,
}

#[derive(Debug, Serialize)]
struct ProviderRuntimeSnapshotResponse {
    items: Vec<ProviderRuntimeItemResponse>,
    summary: ProviderRuntimeSummary,
}

fn merge_transform_diagnostics(
    items: Vec<ProviderRuntimeItem>,
    diagnostics: TransformProviderApiDiagnosticsSnapshot,
) -> Vec<ProviderRuntimeItemResponse> {
    let mut signals = diagnostics
        .signals
        .into_iter()
        .map(|signal| ((signal.provider_id, signal.channel_api), signal))
        .collect::<HashMap<_, _>>();
    items
        .into_iter()
        .map(|runtime| {
            let key = (runtime.provider_id, runtime.channel_api);
            ProviderRuntimeItemResponse {
                runtime,
                transform_diagnostics: signals
                    .remove(&key)
                    .unwrap_or_else(|| TransformProviderApiDiagnosticsSignal::empty(key.0, key.1)),
            }
        })
        .collect()
}

async fn provider_runtime_snapshot(
    State(app_state): State<Arc<AppState>>,
    Query(params): Query<ProviderRuntimeListParams>,
) -> Result<HttpResult<ProviderRuntimeSnapshotResponse>, ManagerApiError> {
    let evaluated_at = Utc::now().timestamp_millis();
    let window = params
        .window
        .unwrap_or_else(|| app_state.metrics().default_provider_runtime_window());
    let mut items = app_state
        .metrics()
        .build_provider_runtime_items(window, params.only_enabled, evaluated_at)
        .await?;
    let summary = app_state
        .metrics()
        .provider_runtime_summary_from_items(
            &app_state,
            window,
            &mut items,
            params.only_enabled,
            evaluated_at,
        )
        .await?;
    let diagnostics = app_state
        .admin()
        .transform_diagnostics
        .provider_api_signals(window, evaluated_at)
        .await?;

    if let Some(search) = params.search.as_ref().map(|value| value.trim()) {
        if !search.is_empty() {
            items.retain(|item| search_matches(item, search));
        }
    }

    items.retain(|item| matches_status_filter(item.runtime_level, params.status));
    sort_provider_runtime_items(&mut items, params.sort, params.direction);

    Ok(HttpResult::new(ProviderRuntimeSnapshotResponse {
        items: merge_transform_diagnostics(items, diagnostics),
        summary,
    }))
}

pub(super) fn create_provider_runtime_router() -> StateRouter {
    create_state_router().nest(
        "/provider/runtime",
        create_state_router().route("/snapshot", get(provider_runtime_snapshot)),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode},
    };
    use chrono::Utc;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::create_provider_runtime_router;
    use crate::config::{CacheBackendType, MetricsConfig, RuntimeStateBackendType};
    use crate::service::app_state::{AppState, create_test_app_state};
    use crate::service::runtime::{RuntimeStateBackendHealth, RuntimeStateBackendStatus};
    use cyder_database::provider::{NewProvider, NewProviderApiKey, ProviderApiKeyRepository};
    use cyder_database::{
        StoredSecretEnvelope, TestDatabase,
        request_record::{RequestRecordRepository, success_record_fixture},
        transform_diagnostics::TRANSFORM_DIAGNOSTICS_PROVIDER_API_DATA_QUERY_COUNT,
    };
    use cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, CHANNEL_RULES_VERSION,
            ChannelApiId, ChannelApiIdentity, ChannelConfig, ChannelCredentialForm, ChannelType,
            FrozenChannelApiIdentity, FrozenChannelApiIdentityInput, KnownApiRootConfig,
        },
        enums::{DownstreamProtocol, ProviderApiKeyMode},
        provider::ProviderCredentialSummary,
        request_evidence::{
            DiagnosticCollectorV5, DiagnosticDetailV5, EvidenceEnvelopeV16,
            EvidenceEnvelopeV16Input, FrozenRequestPatchSnapshot, ModelSnapshot, ProviderSnapshot,
            RequestRecord, SelectedChannelApiSnapshot, TargetSnapshot, TransformAction,
            TransformIssueDetailV3, TransformOutcomeKind, TransformPhase, TransformReasonCode,
            TransformSegmentSummaryDetailV3, TransformSegmentV3, TransformSemanticUnit,
        },
        request_patch::evaluate_request_patch_variants_for_channel,
    };

    fn with_metrics_config(
        app_state: Arc<AppState>,
        metrics_config: MetricsConfig,
    ) -> Arc<AppState> {
        Arc::new(
            (*app_state)
                .clone()
                .with_metrics_config_for_test(metrics_config),
        )
    }

    fn with_unavailable_redis_runtime_backend(app_state: Arc<AppState>) -> Arc<AppState> {
        Arc::new((*app_state).clone().with_runtime_backend_operator_for_test(
            RuntimeStateBackendStatus {
                catalog_cache_backend: CacheBackendType::Memory,
                configured_backend: RuntimeStateBackendType::Redis,
                effective_backend: RuntimeStateBackendType::Redis,
                fallback_reason: None,
                last_error: None,
                last_checked_at: 1,
            },
            RuntimeStateBackendHealth::redis_without_pool(),
        ))
    }

    async fn send(app_state: &Arc<AppState>, uri: &str) -> axum::response::Response {
        create_provider_runtime_router()
            .with_state(Arc::clone(app_state))
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request should build"),
            )
            .await
            .expect("provider runtime router should respond")
    }

    async fn response_json(response: axum::response::Response) -> Value {
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body should read");
        serde_json::from_slice(&body).expect("response should be JSON")
    }

    async fn insert_provider(
        database: &cyder_database::runtime::DatabaseRuntime,
        id: i64,
        is_enabled: bool,
    ) {
        cyder_database::provider::ProviderRepository::create(
            database,
            &NewProvider {
                id,
                provider_key: format!("provider-{id}"),
                name: format!("Provider {id}"),
                is_enabled,
                created_at: 1,
                updated_at: 1,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                        cyder_domain::channel::ChannelType::Openai,
                    ),
                    base_url_override: Some("https://example.com/v1".to_string()),
                    use_proxy: false,
                }),
            },
        )
        .await
        .expect("provider should insert");
        ProviderApiKeyRepository::insert(
            database,
            &NewProviderApiKey {
                id: id * 10 + 1,
                provider_id: id,
                credential_form: ChannelCredentialForm::ApiKey,
                description: Some("provider runtime fixture".to_string()),
                key_prefix: "sk-test".to_string(),
                key_last4: "test".to_string(),
                encrypted_secret: StoredSecretEnvelope::new(
                    vec![id as u8],
                    vec![1; 24],
                    1,
                    "a".repeat(64),
                ),
                secret_hmac: "b".repeat(64),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .expect("provider runtime credential should insert");
        cyder_database::model::ModelRepository::create(
            database,
            id,
            &format!("model-{id}"),
            Some(&format!("upstream-model-{id}")),
            cyder_domain::enums::ModelKind::Chat,
            cyder_domain::enums::BillingMode::Free,
            true,
        )
        .await
        .expect("provider runtime model should insert");
    }

    async fn insert_provider_without_model(
        database: &cyder_database::runtime::DatabaseRuntime,
        id: i64,
        is_enabled: bool,
    ) {
        cyder_database::provider::ProviderRepository::create(
            database,
            &NewProvider {
                id,
                provider_key: format!("provider-{id}"),
                name: format!("Provider {id}"),
                is_enabled,
                created_at: 1,
                updated_at: 1,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                        cyder_domain::channel::ChannelType::Openai,
                    ),
                    base_url_override: Some("https://example.com/v1".to_string()),
                    use_proxy: false,
                }),
            },
        )
        .await
        .expect("provider without source should insert");
    }

    async fn seed_evidence_api_key(database: &TestDatabase) {
        database
            .execute_sqlite_batch(
                "BEGIN;
                 INSERT INTO api_key (
                    id, current_version_id, current_name, description, revision,
                    deleted_at, created_at, updated_at
                 ) VALUES (101, 102, 'provider-runtime-key', NULL, 0, NULL, 1, 1);
                 INSERT INTO api_key_version (
                    id, api_key_id, version_no, name, is_enabled, expires_at,
                    default_action, rate_limit_rpm, max_concurrent_requests,
                    quota_daily_requests, quota_daily_tokens, quota_monthly_tokens, created_at
                 ) VALUES (102, 101, 1, 'provider-runtime-key', TRUE, NULL, 'ALLOW', NULL, NULL, NULL, NULL, NULL, 1);
                 INSERT INTO api_key_credential (
                    id, api_key_id, api_key_hash, key_prefix, key_last4,
                    secret_ciphertext, secret_nonce, secret_format_version,
                    secret_key_fingerprint, created_at, revoked_at
                 ) VALUES (103, 101, 'provider-runtime-hash', 'cyde', 'last', NULL, NULL, NULL, NULL, 1, NULL);
                 COMMIT;",
            )
            .await
            .expect("provider runtime API key identity should insert");
    }

    async fn persist_transform_record(
        database: &cyder_database::runtime::DatabaseRuntime,
        request_id: &str,
        received_at: i64,
        provider_id: i64,
        downstream_protocol: DownstreamProtocol,
        with_diagnostics: bool,
        with_attention: bool,
    ) {
        let mut input = success_record_fixture(request_id, received_at).into_input_for_test();
        input.downstream_protocol = downstream_protocol;
        if downstream_protocol == DownstreamProtocol::Anthropic {
            input.downstream_request_url =
                cyder_domain::request_evidence::normalize_url("/ai/anthropic/v1/messages");
        }
        let model = cyder_database::model::ModelRepository::get_by_name_and_provider_id(
            database,
            &format!("model-{provider_id}"),
            provider_id,
        )
        .await
        .expect("provider runtime model should load")
        .expect("provider runtime model should exist");
        let model = cyder_database::model::ModelVersionedRepository::get(database, model.id)
            .await
            .expect("provider runtime model aggregate should load");
        let channel_api = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        };
        let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id,
            provider_version_id: provider_id,
            model_id: model.root.id,
            model_version_id: model.current.id,
            api: channel_api,
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .expect("provider runtime frozen API identity should be valid");
        let patch = FrozenRequestPatchSnapshot::capture(
            identity,
            &evaluate_request_patch_variants_for_channel(
                &[],
                provider_id,
                ChannelType::Openai,
                ApiRequestContractId::ChatCompletions,
                Some(model.root.id),
                None,
            ),
        )
        .expect("provider runtime empty Patch evaluation should be executable");
        let credential = ProviderCredentialSummary {
            id: provider_id * 10 + 1,
            provider_id,
            credential_form: ChannelCredentialForm::ApiKey,
            description: None,
            key_prefix: "sk-test".to_string(),
            key_last4: "test".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        };
        input.target = Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: provider_id,
                version_id: provider_id,
                provider_key: format!("provider-{provider_id}"),
                name: format!("Provider {provider_id}"),
            },
            model: ModelSnapshot {
                id: model.root.id,
                version_id: model.current.id,
                name: model.current.public_name,
                real_model_name: model.current.upstream_model_name,
                model_kind: model.root.model_kind,
            },
            channel_api: Some(
                SelectedChannelApiSnapshot::current_for_test(
                    identity,
                    input.downstream_protocol,
                    Some(&credential),
                    Some(patch),
                )
                .expect("provider runtime selected API snapshot should be valid"),
            ),
        });
        let record = RequestRecord::try_new(input)
            .expect("provider runtime RequestRecord fixture should be valid");
        let diagnostics = if with_attention {
            let mut diagnostics = DiagnosticCollectorV5::new(record.request_id().clone());
            diagnostics
                .record_transform_segment(
                    cyder_domain::enums::ExecutionStage::UpstreamResponse,
                    5,
                    TransformSegmentV3::NonStreamResponse,
                    vec![
                        DiagnosticDetailV5::TransformIssueGrouped(TransformIssueDetailV3 {
                            segment: TransformSegmentV3::NonStreamResponse,
                            phase: TransformPhase::ResponseDecode,
                            semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                            outcome: TransformOutcomeKind::ControlledLossMajor,
                            action: TransformAction::Drop,
                            reason_code: TransformReasonCode::DeterministicTextDowngrade,
                            occurrence_count: 1,
                            first_internal_sequence: 1,
                            failure_origin: None,
                        }),
                        DiagnosticDetailV5::TransformSegmentSummarized(
                            TransformSegmentSummaryDetailV3 {
                                segment: TransformSegmentV3::NonStreamResponse,
                                total_fact_count: 1,
                                internal_retained_count: 1,
                                internal_dropped_count: 0,
                                issue_group_retained_count: 1,
                                omitted_fatal_issue_fact_count: 0,
                                omitted_reject_issue_fact_count: 0,
                                omitted_major_loss_issue_fact_count: 0,
                                omitted_observation_degraded_issue_fact_count: 0,
                                omitted_minor_loss_issue_fact_count: 0,
                                passthrough_count: 0,
                                lossless_count: 0,
                                controlled_loss_minor_count: 0,
                                controlled_loss_major_count: 1,
                                explicit_reject_count: 0,
                                fatal_error_count: 0,
                                observation_degraded_count: 0,
                                highest_outcome: TransformOutcomeKind::ControlledLossMajor,
                            },
                        ),
                    ],
                )
                .expect("provider runtime transform attention fixture should be valid");
            diagnostics.into_events()
        } else if with_diagnostics {
            let mut diagnostics = DiagnosticCollectorV5::new(record.request_id().clone());
            diagnostics
                .record_transform_segment(
                    cyder_domain::enums::ExecutionStage::UpstreamResponse,
                    5,
                    TransformSegmentV3::NonStreamResponse,
                    vec![DiagnosticDetailV5::TransformSegmentSummarized(
                        TransformSegmentSummaryDetailV3 {
                            segment: TransformSegmentV3::NonStreamResponse,
                            total_fact_count: 1,
                            internal_retained_count: 1,
                            internal_dropped_count: 0,
                            issue_group_retained_count: 0,
                            omitted_fatal_issue_fact_count: 0,
                            omitted_reject_issue_fact_count: 0,
                            omitted_major_loss_issue_fact_count: 0,
                            omitted_observation_degraded_issue_fact_count: 0,
                            omitted_minor_loss_issue_fact_count: 0,
                            passthrough_count: 0,
                            lossless_count: 1,
                            controlled_loss_minor_count: 0,
                            controlled_loss_major_count: 0,
                            explicit_reject_count: 0,
                            fatal_error_count: 0,
                            observation_degraded_count: 0,
                            highest_outcome: TransformOutcomeKind::Lossless,
                        },
                    )],
                )
                .expect("provider runtime healthy transform fixture should be valid");
            diagnostics.into_events()
        } else {
            Vec::new()
        };
        let base = cyder_database::request_record::terminal_envelope_fixture(record.clone())
            .expect("provider runtime base envelope should be valid");
        let envelope = EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
            request_record: record,
            usage_fact: base.usage_fact().cloned(),
            billing_context: base.billing_context().cloned(),
            rating_context: base.rating_context().cloned(),
            initial_cost_fact: base.initial_cost_fact().cloned(),
            usd_initial_capture: base.usd_initial_capture().cloned(),
            terminal_credit: None,
            diagnostic_events: diagnostics,
            artifact_initial_manifests: Vec::new(),
        })
        .expect("Transform runtime fixture should be valid");
        RequestRecordRepository::persist_envelope(database, &envelope)
            .await
            .unwrap_or_else(|error| {
                panic!("Transform runtime fixture {request_id} should persist: {error:?}")
            });
    }

    #[tokio::test]
    async fn snapshot_uses_config_default_window_and_query_override() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-default-window.sqlite").await;
        (async {
            let app_state = create_test_app_state(context.clone()).await;
            let app_state = with_metrics_config(
                app_state,
                MetricsConfig {
                    provider_runtime_default_window_seconds: 900,
                    ..MetricsConfig::default()
                },
            );

            let response = send(&app_state, "/provider/runtime/snapshot").await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(
                body.pointer("/data/summary/window").and_then(Value::as_str),
                Some("15m")
            );

            let response = send(&app_state, "/provider/runtime/snapshot?window=6h").await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(
                body.pointer("/data/summary/window").and_then(Value::as_str),
                Some("6h")
            );
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_falls_back_to_one_hour_for_invalid_config_default_window() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-invalid-default-window.sqlite")
                .await;
        (async {
            let app_state = create_test_app_state(context.clone()).await;
            let app_state = with_metrics_config(
                app_state,
                MetricsConfig {
                    provider_runtime_default_window_seconds: 42,
                    ..MetricsConfig::default()
                },
            );

            let response = send(&app_state, "/provider/runtime/snapshot").await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(
                body.pointer("/data/summary/window").and_then(Value::as_str),
                Some("1h")
            );
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_rejects_unknown_sort_values() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-invalid-sort.sqlite").await;
        (async {
            let app_state = create_test_app_state(context.clone()).await;
            let response = send(&app_state, "/provider/runtime/snapshot?sort=unknown").await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_counts_instance_enabled_apis_and_keeps_disabled_rows() {
        let context = TestDatabase::new_sqlite_default("provider-runtime-policy.sqlite").await;
        insert_provider(&context, 1, true).await;
        let app_state = create_test_app_state(context.clone()).await;
        let provider = cyder_database::provider::ProviderRepository::get_by_id(&context, 1)
            .await
            .unwrap();
        let mut config = provider.channel_config.clone();
        config
            .set_generation_api_policy(
                cyder_domain::channel::GenerationApiPolicy::try_new(
                    ChannelType::Openai,
                    ChannelApiId::Responses,
                    [ChannelApiId::ChatCompletions],
                )
                .unwrap(),
            )
            .unwrap();
        app_state
            .admin()
            .provider
            .update_provider(
                1,
                crate::service::admin::provider::ProviderUpdateInput {
                    expected_revision: provider.revision,
                    name: provider.name.clone(),
                    is_enabled: true,
                    credential_selection_mode: provider.credential_selection_mode.clone(),
                    channel_type: ChannelType::Openai,
                    channel_config: config,
                    balance_query_config: None,
                },
            )
            .await
            .unwrap();
        let response = send(&app_state, "/provider/runtime/snapshot").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = response_json(response).await;
        assert_eq!(body["data"]["summary"]["total_channel_api_count"], 3);
        assert_eq!(body["data"]["summary"]["enabled_channel_api_count"], 2);
        let items = body["data"]["items"].as_array().unwrap();
        let chat = items
            .iter()
            .find(|item| item["channel_api"]["api_id"] == "chat_completions")
            .unwrap();
        assert_eq!(chat["api_is_enabled"], false);
        assert!(
            items
                .iter()
                .filter(|item| item["channel_api"]["api_id"] != "chat_completions")
                .all(|item| item["api_is_enabled"] == true)
        );
    }

    #[tokio::test]
    async fn snapshot_builds_summary_and_filtered_items_from_one_provider_set() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-snapshot-filter.sqlite").await;
        (async {
            insert_provider(&context, 1, true).await;
            insert_provider(&context, 2, false).await;
            insert_provider_without_model(&context, 3, true).await;
            let app_state = create_test_app_state(context.clone()).await;

            let response = send(&app_state, "/provider/runtime/snapshot").await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(
                body.pointer("/data/summary/total_provider_count")
                    .and_then(Value::as_i64),
                Some(2)
            );
            assert_eq!(
                body.pointer("/data/summary/enabled_provider_count")
                    .and_then(Value::as_i64),
                Some(2)
            );
            assert_eq!(
                body.pointer("/data/summary/total_channel_api_count")
                    .and_then(Value::as_i64),
                Some(6)
            );
            assert_eq!(
                body.pointer("/data/summary/enabled_channel_api_count")
                    .and_then(Value::as_i64),
                Some(6)
            );
            assert_eq!(
                body.pointer("/data/items")
                    .and_then(Value::as_array)
                    .map(Vec::len),
                Some(6)
            );
            assert_eq!(
                body.pointer("/data/items/0/channel_api/channel_type")
                    .and_then(Value::as_str),
                Some("OPENAI")
            );
            assert_eq!(
                body.pointer("/data/items/0/channel_api/api_id")
                    .and_then(Value::as_str),
                Some("embeddings")
            );
            assert_eq!(
                body.pointer("/data/items/0/channel_api_root")
                    .and_then(Value::as_str),
                Some("https://example.com/v1")
            );
            assert_eq!(
                body.pointer("/data/items/0/runtime_level")
                    .and_then(Value::as_str),
                Some("no_traffic")
            );
            assert_eq!(
                body.pointer("/data/items/0/transform_diagnostics/channel_api/api_id")
                    .and_then(Value::as_str),
                Some("embeddings")
            );
            assert_eq!(
                body.pointer("/data/items/0/transform_diagnostics/scope_request_count")
                    .and_then(Value::as_i64),
                Some(0)
            );

            let response = send(
                &app_state,
                "/provider/runtime/snapshot?only_enabled=false&search=no-match",
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(
                body.pointer("/data/summary/total_provider_count")
                    .and_then(Value::as_i64),
                Some(3)
            );
            assert_eq!(
                body.pointer("/data/summary/enabled_provider_count")
                    .and_then(Value::as_i64),
                Some(2)
            );
            assert_eq!(
                body.pointer("/data/summary/total_channel_api_count")
                    .and_then(Value::as_i64),
                Some(9)
            );
            assert_eq!(
                body.pointer("/data/summary/enabled_channel_api_count")
                    .and_then(Value::as_i64),
                Some(6)
            );
            assert_eq!(
                body.pointer("/data/items")
                    .and_then(Value::as_array)
                    .map(Vec::len),
                Some(0)
            );
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_propagates_runtime_backend_health_failure_to_every_item() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-backend-degraded.sqlite").await;
        (async {
            insert_provider(&context, 1, true).await;
            insert_provider(&context, 2, true).await;
            let app_state = create_test_app_state(context.clone()).await;
            let app_state = with_unavailable_redis_runtime_backend(app_state);

            let response = send(&app_state, "/provider/runtime/snapshot").await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            let summary_error = body
                .pointer("/data/summary/runtime_state_backend/last_error")
                .and_then(Value::as_str)
                .expect("summary should expose the Redis health failure");
            assert_eq!(
                body.pointer("/data/summary/runtime_state_backend/runtime_degraded")
                    .and_then(Value::as_bool),
                Some(true)
            );

            let items = body
                .pointer("/data/items")
                .and_then(Value::as_array)
                .expect("snapshot should contain runtime items");
            assert_eq!(items.len(), 6);
            for item in items {
                assert_eq!(
                    item.get("runtime_state_backend_degraded")
                        .and_then(Value::as_bool),
                    Some(true)
                );
                assert_eq!(
                    item.get("runtime_state_backend_error")
                        .and_then(Value::as_str),
                    Some(summary_error)
                );
            }
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_merges_empty_healthy_attention_and_unclassified_channel_api_signals() {
        let context = TestDatabase::new_sqlite_default(
            "provider-runtime-transform-diagnostics-contract.sqlite",
        )
        .await;
        (async {
            seed_evidence_api_key(&context).await;
            for provider_id in 1..=4 {
                insert_provider(&context, provider_id, true).await;
            }
            let now = Utc::now().timestamp_millis();
            persist_transform_record(
                &context,
                "84000000-0000-4000-8000-000000000001",
                now - 3_000,
                2,
                DownstreamProtocol::Openai,
                true,
                false,
            )
            .await;
            persist_transform_record(
                &context,
                "84000000-0000-4000-8000-000000000002",
                now - 2_000,
                3,
                DownstreamProtocol::Openai,
                true,
                true,
            )
            .await;
            persist_transform_record(
                &context,
                "84000000-0000-4000-8000-000000000003",
                now - 1_000,
                4,
                DownstreamProtocol::Anthropic,
                false,
                false,
            )
            .await;
            let app_state = create_test_app_state(context.clone()).await;

            let response = send(
                &app_state,
                "/provider/runtime/snapshot?window=15m&sort=request_count&direction=asc",
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            assert_eq!(body["data"]["summary"]["window"], "15m");
            let items = body["data"]["items"].as_array().unwrap();
            assert_eq!(items.len(), 12);
            let by_channel_api = items
                .iter()
                .map(|item| {
                    (
                        (
                            item["provider_id"].as_i64().unwrap(),
                            item["channel_api"]["api_id"].as_str().unwrap(),
                        ),
                        item,
                    )
                })
                .collect::<std::collections::HashMap<_, _>>();

            let empty = &by_channel_api[&(1, "chat_completions")]["transform_diagnostics"];
            assert_eq!(empty["scope_request_count"], 0);
            assert_eq!(empty["highest_attention_outcome"], Value::Null);

            let healthy = &by_channel_api[&(2, "chat_completions")]["transform_diagnostics"];
            assert_eq!(healthy["scope_request_count"], 1);
            assert_eq!(healthy["classified_request_count"], 1);
            assert_eq!(healthy["attention_request_count"], 0);

            let attention = &by_channel_api[&(3, "chat_completions")]["transform_diagnostics"];
            assert_eq!(attention["scope_request_count"], 1);
            assert_eq!(attention["attention_request_count"], 1);
            assert!(attention["highest_attention_outcome"].is_string());
            assert_eq!(attention["highest_attention_request_count"], 1);

            let unclassified = &by_channel_api[&(4, "chat_completions")]["transform_diagnostics"];
            assert_eq!(unclassified["scope_request_count"], 1);
            assert_eq!(unclassified["classified_request_count"], 0);
            assert_eq!(unclassified["attention_request_count"], 0);
            assert_eq!(unclassified["highest_attention_outcome"], Value::Null);
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_batches_provider_apis_and_ignores_historical_unknown_providers() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-transform-batch.sqlite").await;
        (async {
            seed_evidence_api_key(&context).await;
            for provider_id in 1..=100 {
                insert_provider(&context, provider_id, true).await;
            }
            insert_provider(&context, 999, true).await;
            persist_transform_record(
                &context,
                "84000000-0000-4000-8000-000000000099",
                Utc::now().timestamp_millis() - 1_000,
                999,
                DownstreamProtocol::Openai,
                false,
                false,
            )
            .await;
            cyder_database::provider::ProviderRepository::delete(&context, 999)
                .await
                .expect("historical provider should soft delete");
            let app_state = create_test_app_state(context.clone()).await;
            let response = send(&app_state, "/provider/runtime/snapshot?window=1h").await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            let items = body["data"]["items"].as_array().unwrap();
            assert_eq!(items.len(), 300);
            assert_eq!(TRANSFORM_DIAGNOSTICS_PROVIDER_API_DATA_QUERY_COUNT, 1);
            assert!(items.iter().all(|item| {
                item["transform_diagnostics"]["scope_request_count"] == 0
                    && item["transform_diagnostics"]["provider_id"] == item["provider_id"]
                    && item["transform_diagnostics"]["channel_api"] == item["channel_api"]
            }));
            assert!(items.iter().all(|item| item["provider_id"] != 999));
        })
        .await;
    }

    #[tokio::test]
    async fn snapshot_database_failure_is_safe_and_not_partial() {
        let context =
            TestDatabase::new_sqlite_default("provider-runtime-transform-db-failure.sqlite").await;
        insert_provider(&context, 1, true).await;
        let app_state = create_test_app_state(context.clone()).await;
        context.runtime().close_and_drain().await;
        let response = send(&app_state, "/provider/runtime/snapshot").await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = response_json(response).await;
        assert!(body.pointer("/data/items").is_none());
        assert_eq!(body["code"], 1100);
        assert_eq!(body["msg"], "database operation failed");
        assert!(!body.to_string().contains("transform_diagnostics"));
    }
}
