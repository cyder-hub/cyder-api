use std::time::Duration;

use cyder_database::{
    provider::ProviderApiKeyRepository,
    query::{RequestFilters, RequestQueryRepository},
};
use cyder_domain::{
    channel::{ChannelApiId, ChannelApiIdentity, ChannelType},
    enums::{DownstreamProtocol, RequestRecordStatus},
    model::{ModelCapability, ModelCapabilitySet},
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
};
use serde_json::json;

use super::*;
use crate::{
    proxy::{
        direct_execution_regression::images::{ImageRouterFixture, MockUpstream},
        model_diagnostics::conversation::{
            ReasoningObservation, assess_conversation_case, build_conversation_template,
        },
        model_diagnostics::images::{
            ImageResultForm, ImageSizing, ImageUsageObservation,
            assert_conversation_image_response, assert_images_response, build_image_template,
        },
        model_diagnostics::utilities::{assert_utility_response, build_utility_template},
        utility::UtilityOperation,
    },
    service::{
        lifecycle::ShutdownCause,
        model_diagnostics::planner::{
            DiagnosticApiCaseSelection, DiagnosticPlanBuildError, DiagnosticPlanInput, build_plan,
        },
        request_evidence::{RequestCompletionCostApplicability, RequestCompletionPersistence},
    },
};

#[derive(Clone, Copy)]
struct DiagnosticTargetIds {
    provider_id: i64,
    provider_version_id: i64,
    model_id: i64,
    model_version_id: i64,
    credential_id: i64,
}

async fn configure_diagnostic_target(fixture: &ImageRouterFixture) -> DiagnosticTargetIds {
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == fixture.provider_id())
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == fixture.physical_model_id())
        .unwrap();
    let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
        fixture.database(),
        fixture.provider_id(),
    )
    .await
    .unwrap()
    .into_iter()
    .next()
    .unwrap();
    DiagnosticTargetIds {
        provider_id: provider.id,
        provider_version_id: provider.version_id,
        model_id: model.id,
        model_version_id: model.version_id,
        credential_id: credential.id,
    }
}

#[tokio::test]
async fn go_command_formal_diagnostics_share_the_fixed_session_and_native_materializer() {
    use cyder_domain::channel::ChannelConfig;
    for (channel, api) in [
        (ChannelType::OpencodeGo, ChannelApiId::ChatCompletions),
        (ChannelType::OpencodeGo, ChannelApiId::Responses),
        (ChannelType::OpencodeGo, ChannelApiId::Messages),
        (ChannelType::OpencodeGo, ChannelApiId::GenerateContent),
        (ChannelType::CommandCode, ChannelApiId::ChatCompletions),
        (ChannelType::CommandCode, ChannelApiId::Responses),
        (ChannelType::CommandCode, ChannelApiId::Messages),
    ] {
        for stream in [false, true] {
            let (content_type, body) =
                crate::proxy::channel_extension_regression::go_command_upstream_response(
                    api, stream,
                );
            let body = String::from_utf8(body.to_vec()).unwrap().replace(
                "\"ok\"",
                if stream {
                    "\"STREAM_OK\""
                } else {
                    "\"DIAGNOSTIC_OK\""
                },
            );
            let upstream =
                MockUpstream::spawn_raw(content_type, axum::body::Bytes::from(body)).await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "go-command-diagnostics.db",
                channel,
                api,
                &upstream.base_url,
            )
            .await;
            if channel == ChannelType::OpencodeGo {
                fixture
                    .update_channel_config(|c| {
                        let ChannelConfig::OpencodeGo(c) = c else {
                            unreachable!()
                        };
                        c.options.fixed_session_id = Some("diagnostic-fixed".into());
                    })
                    .await;
            }
            let target = configure_diagnostic_target(&fixture).await;
            let case = if stream {
                DiagnosticCaseId::ConversationTextStreaming
            } else {
                DiagnosticCaseId::ConversationTextNonStreaming
            };
            let credential = prepare_disconnect_case(&fixture, target, api, case).await;
            let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
                Arc::clone(fixture.app_state()),
                DiagnosticActor::for_test(fixture.downstream_user_id()),
                credential,
                DiagnosticRequestCancellation::new(),
            )
            .await;
            assert_eq!(
                result.status,
                cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
                "{channel:?}/{api:?}/{stream}: {result:?}"
            );
            assert_eq!(result.request_ids.len(), 1);
            assert!(result.billing_confirmed);
            let terminal = fixture.committed_terminal(&result.request_ids[0]).await;
            assert_eq!(terminal.input().record.api_id, Some(api));
            assert_eq!(
                serde_json::to_value(terminal.input().record.request_source).unwrap(),
                "ADMIN_DIAGNOSTIC"
            );
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1);
            assert_eq!(
                requests[0]
                    .headers
                    .get("x-opencode-session")
                    .map(|s| s.to_str().unwrap()),
                (channel == ChannelType::OpencodeGo).then_some("diagnostic-fixed")
            );
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn ollama_cloud_formal_diagnostics_record_cost_without_wallet_debit() {
    use cyder_database::user::self_credit::UserSelfCreditRepository;
    use cyder_domain::{model::BillingScene, usage::observation::TOKEN_INPUT_STANDARD};
    let channel = ChannelType::OllamaCloud;
    for api in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let (content_type, raw) =
            crate::proxy::channel_extension_regression::upstream_response(api, false);
        let mut body: serde_json::Value = serde_json::from_slice(raw).unwrap();
        let text = match api {
            ChannelApiId::ChatCompletions => {
                body["usage"]["prompt_tokens_details"] = json!({"cached_tokens":0});
                "/choices/0/message/content"
            }
            ChannelApiId::Responses => {
                body["usage"]["input_tokens_details"] = json!({"cached_tokens":0});
                "/output/0/content/0/text"
            }
            ChannelApiId::Messages => {
                body["usage"]["cache_read_input_tokens"] = json!(0);
                body["usage"]["cache_creation_input_tokens"] = json!(0);
                "/content/0/text"
            }
            _ => unreachable!(),
        };
        *body.pointer_mut(text).unwrap() = json!("DIAGNOSTIC_OK");
        let upstream =
            MockUpstream::spawn_raw(content_type, axum::body::Bytes::from(body.to_string())).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "ollama-cloud-diagnostics.sqlite",
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        fixture
            .make_scenes_metered(&[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 3_000_000)])
            .await;
        let target = configure_diagnostic_target(&fixture).await;
        let credential = prepare_disconnect_case(
            &fixture,
            target,
            api,
            DiagnosticCaseId::ConversationTextNonStreaming,
        )
        .await;
        let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
            Arc::clone(fixture.app_state()),
            DiagnosticActor::for_test(fixture.downstream_user_id()),
            credential,
            DiagnosticRequestCancellation::new(),
        )
        .await;
        assert_eq!(
            result.status,
            cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
            "{api:?}: {result:?}"
        );
        assert!(result.billing_confirmed);
        assert_eq!(result.request_ids.len(), 1);
        let id = &result.request_ids[0];
        let terminal = fixture.committed_terminal(id).await;
        let saved = terminal.input();
        assert_eq!(saved.record.api_id, Some(api));
        assert_eq!(saved.record.user_id.get(), fixture.downstream_user_id());
        assert!(saved.record.api_key_id.is_none());
        assert!(saved.record.api_key_credential_id.is_none());
        assert_eq!(
            saved.record.provider_credential_id.unwrap().get(),
            target.credential_id
        );
        assert_eq!(
            saved.record.request_source,
            cyder_domain::request_evidence::facts::RequestSource::AdminDiagnostic
        );
        assert_eq!(saved.data.primary_wallet_amount_picos.get(), 0);
        let ledger = UserSelfCreditRepository::transactions(
            fixture.database(),
            fixture.downstream_user_id(),
            i64::MAX,
            None,
            100,
        )
        .await
        .unwrap();
        assert_eq!(saved.data.primary_amount_picos.get(), 6_000_000);
        assert!(
            ledger
                .items
                .iter()
                .all(|row| row.kind != cyder_domain::credit::CreditTransactionKind::CostDebit)
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn preview_prepare_and_signed_single_case_execution_are_stateless_and_exact() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-plan","object":"response","created_at":1,"status":"completed",
        "model":"upstream-image-model",
        "output":[{"type":"message","id":"msg-plan","role":"assistant","content":[{"type":"output_text","text":"DIAGNOSTIC_OK"}]}],
        "usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-plan-execute.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let base = |intent, fingerprint| DiagnosticPlanInput {
        manager_id: fixture.downstream_user_id(),
        provider_id: target.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelQuick,
        model_id: Some(target.model_id),
        provider_credential_id: Some(target.credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: Vec::new(),
        case_ids: Vec::new(),
        api_case_selections: Vec::new(),
        preview_fingerprint: fingerprint,
    };
    let preview = build_plan(
        fixture.app_state(),
        base(
            cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(preview.items.len(), 1);
    assert!(preview.items[0].execution_credential.is_none());
    assert!(upstream.requests().await.is_empty());

    assert!(matches!(
        build_plan(
            fixture.app_state(),
            base(
                cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
                Some("0".repeat(64)),
            ),
        )
        .await,
        Err(DiagnosticPlanBuildError::PreviewStale)
    ));
    assert!(upstream.requests().await.is_empty());

    let prepared = build_plan(
        fixture.app_state(),
        base(
            cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
            Some(preview.fingerprint),
        ),
    )
    .await
    .unwrap();
    let token = prepared.items[0].execution_credential.as_ref().unwrap();
    let credential = fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(
            token,
            fixture.downstream_user_id(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        DiagnosticRequestCancellation::new(),
    )
    .await;
    assert_eq!(
        result.status,
        cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
        "{result:?}"
    );
    assert_eq!(result.request_ids.len(), 1);
    assert_eq!(upstream.requests().await.len(), 1);
    let persisted =
        RequestQueryRepository::get_request(fixture.database(), result.request_ids[0].clone())
            .await
            .unwrap();
    assert_eq!(persisted.record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(prepared.entry_kind, DiagnosticEntryKind::ModelQuick);
    assert_eq!(
        prepared.items[0].case_id,
        DiagnosticCaseId::ConversationTextNonStreaming
    );
    assert_eq!(persisted.record.api_id.as_deref(), Some("responses"));
    let diagnostic_page = RequestQueryRepository::list_numbered(
        fixture.database(),
        RequestFilters {
            request_source: Some("ADMIN_DIAGNOSTIC".into()),
            ..Default::default()
        },
        i64::MAX,
        1,
        10,
    )
    .await
    .unwrap();
    assert_eq!(diagnostic_page.total, 1);
    let standard_page = RequestQueryRepository::list_numbered(
        fixture.database(),
        RequestFilters {
            request_source: Some("STANDARD".into()),
            ..Default::default()
        },
        i64::MAX,
        1,
        10,
    )
    .await
    .unwrap();
    assert_eq!(standard_page.total, 0);
    let (ordinary, ordinary_id) = fixture.post_json("/openai/responses", json!({
        "model": fixture.requested_model(), "input": "ordinary same consumer", "stream": false,
    })).await;
    let (status, body) = crate::proxy::direct_execution_regression::images::consume(ordinary).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let ordinary = fixture.committed_terminal(&ordinary_id).await;
    assert_eq!(
        ordinary.input().record.api_key_id.unwrap().get(),
        fixture.downstream_key_id()
    );
    assert_eq!(persisted.record.api_key_id, None);
    assert_eq!(
        ordinary.input().record.request_source,
        cyder_domain::request_evidence::facts::RequestSource::Standard
    );
    let shape = crate::diagnostic_fixture::sqlite_diagnostic_facts(
        fixture.test_database().database_url(),
        None,
    );
    assert_eq!(
        shape.operation_count, 0,
        "neither formal nor ordinary dispatch creates operation records"
    );
    assert_eq!(upstream.requests().await.len(), 2);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn formal_chat_diagnostics_use_saved_targets_without_persisting_context() {
    for (channel, name) in [
        (ChannelType::Xai, "diagnostic-xai-chat.sqlite"),
        (ChannelType::NewApi, "diagnostic-newapi-chat.sqlite"),
    ] {
        let upstream = MockUpstream::spawn(json!({
            "id":"chat-diagnostic","object":"chat.completion","model":"upstream-image-model",
            "choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
        }))
        .await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            name,
            channel,
            ChannelApiId::ChatCompletions,
            &upstream.base_url,
        )
        .await;
        let target = configure_diagnostic_target(&fixture).await;
        let input = |intent, preview_fingerprint| DiagnosticPlanInput {
            manager_id: fixture.downstream_user_id(),
            provider_id: target.provider_id,
            intent,
            entry_kind: DiagnosticEntryKind::ModelQuick,
            model_id: Some(target.model_id),
            provider_credential_id: Some(target.credential_id),
            reference_model_id: None,
            host_model_id: None,
            api_ids: Vec::new(),
            case_ids: Vec::new(),
            api_case_selections: Vec::new(),
            preview_fingerprint,
        };
        let preview = build_plan(
            fixture.app_state(),
            input(
                cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
                None,
            ),
        )
        .await
        .unwrap();
        assert_eq!(preview.items[0].api.api_id, ChannelApiId::ChatCompletions);
        let prepared = build_plan(
            fixture.app_state(),
            input(
                cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
                Some(preview.fingerprint),
            ),
        )
        .await
        .unwrap();
        let credential = fixture
            .app_state()
            .model_diagnostics()
            .authority()
            .verify(
                prepared.items[0].execution_credential.as_ref().unwrap(),
                fixture.downstream_user_id(),
                chrono::Utc::now().timestamp(),
            )
            .unwrap();
        assert_eq!(
            serde_json::to_value(&credential)
                .unwrap()
                .as_object()
                .unwrap()
                .len(),
            14
        );
        let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
            Arc::clone(fixture.app_state()),
            DiagnosticActor::for_test(fixture.downstream_user_id()),
            credential,
            DiagnosticRequestCancellation::new(),
        )
        .await;
        assert_eq!(
            result.status,
            cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
            "{channel:?}: {result:?}"
        );
        assert!(result.billing_confirmed);
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/v1/chat/completions");
        assert_eq!(
            requests[0].headers.get("authorization").unwrap(),
            "Bearer image-provider-secret"
        );
        let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(sent["model"], "upstream-image-model");
        assert_eq!(
            sent["messages"][0]["content"],
            "Reply with exactly DIAGNOSTIC_OK."
        );
        assert!(sent.get("max_completion_tokens").is_none());
        let record =
            RequestQueryRepository::get_request(fixture.database(), result.request_ids[0].clone())
                .await
                .unwrap();
        assert_eq!(record.record.request_source, "ADMIN_DIAGNOSTIC");
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn consumer_key_disabled_after_prepare_does_not_prevent_diagnostic_dispatch() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-must-not-send","object":"response","created_at":1,"status":"completed",
        "model":"upstream-image-model","output":[]
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-consumer-disabled.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let input = |intent, fingerprint| DiagnosticPlanInput {
        manager_id: fixture.downstream_user_id(),
        provider_id: target.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelQuick,
        model_id: Some(target.model_id),
        provider_credential_id: Some(target.credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: Vec::new(),
        case_ids: Vec::new(),
        api_case_selections: Vec::new(),
        preview_fingerprint: fingerprint,
    };
    let preview = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
            None,
        ),
    )
    .await
    .unwrap();
    let prepared = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
            Some(preview.fingerprint),
        ),
    )
    .await
    .unwrap();
    let token = prepared.items[0].execution_credential.as_ref().unwrap();
    let credential = fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(
            token,
            fixture.downstream_user_id(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    {
        fixture
            .update_key(|draft| {
                draft.is_enabled = false;
            })
            .await
            .unwrap();
    };
    let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        DiagnosticRequestCancellation::new(),
    )
    .await;
    assert_eq!(
        result.status,
        cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Failed
    );
    assert_eq!(result.request_ids.len(), 1);
    assert_eq!(upstream.requests().await.len(), 1);
    assert!(
        fixture
            .committed_terminal(&result.request_ids[0])
            .await
            .input()
            .record
            .api_key_id
            .is_none()
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn consumer_change_between_sequence_steps_does_not_affect_diagnostics() {
    let first = json!({
        "id":"chatcmpl-consumer-step-1","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{
            "id":"call-consumer-binding","type":"function","function":{"name":"diagnostic_add","arguments":"{\"left\":2,\"right\":3}"}
        }]},"finish_reason":"tool_calls"}],
        "usage":{"prompt_tokens":8,"completion_tokens":4,"total_tokens":12}
    });
    let second = json!({
        "id":"chatcmpl-consumer-step-2","object":"chat.completion","created":2,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"TOOL_OK"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":12,"completion_tokens":2,"total_tokens":14}
    });
    let upstream = MockUpstream::spawn_sequence(
        [first, second]
            .into_iter()
            .map(|response| {
                (
                    "application/json",
                    serde_json::to_vec(&response).unwrap().into(),
                )
            })
            .collect(),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-consumer-change-between-steps.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let credential = prepare_disconnect_case(
        &fixture,
        target,
        ChannelApiId::ChatCompletions,
        DiagnosticCaseId::ConversationToolNonStreaming,
    )
    .await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let cancellation = DiagnosticRequestCancellation::with_test_gates(
        Some((Arc::clone(&entered), Arc::clone(&release))),
        None,
    );
    let execution = tokio::spawn(
        crate::proxy::model_diagnostics::runner::execute_prepared_case(
            Arc::clone(fixture.app_state()),
            DiagnosticActor::for_test(fixture.downstream_user_id()),
            credential,
            cancellation,
        ),
    );

    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .expect("diagnostic should reach the explicit sequence gate");
    fixture
        .update_key(|draft| draft.is_enabled = false)
        .await
        .unwrap();
    release.notify_one();

    let result = execution.await.unwrap();
    assert_eq!(
        result.status,
        cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded
    );
    assert_eq!(result.request_ids.len(), 2);
    assert_eq!(upstream.requests().await.len(), 2);

    for request_id in result.request_ids {
        let terminal = fixture.committed_terminal(&request_id).await;
        assert!(terminal.input().record.api_key_id.is_none());
    }
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn non_stream_conversation_uses_the_exact_diagnostic_target_and_committed_receipt() {
    let upstream = MockUpstream::spawn(json!({
        "id":"chatcmpl-diagnostic",
        "object":"chat.completion",
        "created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-conversation-nonstream.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == fixture.provider_id())
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == fixture.physical_model_id())
        .unwrap();
    let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
        fixture.database(),
        fixture.provider_id(),
    )
    .await
    .unwrap()
    .into_iter()
    .next()
    .unwrap();

    let template = build_conversation_template(
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        DiagnosticCaseId::ConversationTextNonStreaming,
        fixture.requested_model(),
    )
    .unwrap();
    let input = |step_ordinal| DiagnosticConversationInput {
        actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        case_id: DiagnosticCaseId::ConversationTextNonStreaming,
        provider_id: provider.id,
        provider_version_id: provider.version_id,
        model_id: model.id,
        model_version_id: model.version_id,
        credential_id: credential.id,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        downstream_protocol: template.downstream_protocol,
        is_stream: template.is_stream,
        requested_patch_suffix: None,
        step_ordinal,
        request: template.request.clone(),
        completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
        cancellation: DiagnosticRequestCancellation::new(),
    };
    for step in [0, u8::MAX] {
        assert!(matches!(
            execute_diagnostic_conversation(Arc::clone(fixture.app_state()), input(step)).await,
            Err(DiagnosticConversationSetupError::DiagnosticContext)
        ));
    }
    assert!(upstream.requests().await.is_empty());
    let outcome = execute_diagnostic_conversation(Arc::clone(fixture.app_state()), input(1))
        .await
        .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(
        response.status,
        axum::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(
        response.headers.get("content-type").unwrap(),
        "application/json"
    );
    let assessment = assess_conversation_case(
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        DiagnosticCaseId::ConversationTextNonStreaming,
        Ok(&response),
    )
    .unwrap();
    assert_eq!(assessment.reasoning, ReasoningObservation::NotApplicable);
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert_eq!(
        receipt.cost.applicability,
        RequestCompletionCostApplicability::Exempt
    );
    assert!(receipt.cost.known_totals.is_empty());
    assert_eq!(
        receipt.cost.exemptions,
        [cyder_domain::model_diagnostics::DiagnosticCostExemption::NoEffectiveRateCard].into()
    );
    assert_eq!(receipt.cost.unknown_component_count, 0);
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer image-provider-secret"
    );

    let request =
        RequestQueryRepository::get_request(fixture.database(), outcome.request_id.clone())
            .await
            .unwrap();
    assert_eq!(request.record.status, "SUCCESS");
    assert_eq!(request.record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(request.record.provider_id, Some(provider.id));
    assert_eq!(
        request.record.provider_version_id,
        Some(provider.version_id)
    );
    assert_eq!(request.record.model_id, Some(model.id));
    assert_eq!(request.record.model_version_id, Some(model.version_id));
    assert_eq!(request.record.provider_credential_id, Some(credential.id));
    assert_eq!(request.record.api_id.as_deref(), Some("chat_completions"));
    let shape = crate::diagnostic_fixture::sqlite_diagnostic_facts(
        fixture.test_database().database_url(),
        Some(&outcome.request_id),
    );
    assert_eq!(
        shape.operation_count, 0,
        "execution produces no operation record"
    );
    assert!(shape.detail_json.is_some());

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn lifecycle_stop_accept_prevents_diagnostic_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unexpected":true})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-conversation-lifecycle-fence.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == fixture.provider_id())
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == fixture.physical_model_id())
        .unwrap();
    let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
        fixture.database(),
        fixture.provider_id(),
    )
    .await
    .unwrap()
    .into_iter()
    .next()
    .unwrap();
    fixture
        .app_state()
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);

    let error = execute_diagnostic_conversation(
        Arc::clone(fixture.app_state()),
        DiagnosticConversationInput {
            actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: DiagnosticCaseId::ConversationTextNonStreaming,
            provider_id: provider.id,
            provider_version_id: provider.version_id,
            model_id: model.id,
            model_version_id: model.version_id,
            credential_id: credential.id,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            downstream_protocol: DownstreamProtocol::Openai,
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: json!({
                "model":fixture.requested_model(),
                "messages":[{"role":"user","content":"must not dispatch"}],
                "stream":false
            }),
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        DiagnosticConversationSetupError::Lifecycle(_)
    ));
    assert!(upstream.requests().await.is_empty());

    upstream.stop().await;
    fixture.close().await;
}

#[allow(clippy::too_many_arguments)]
async fn assert_diagnostic_utility_dispatch(
    database_name: &str,
    channel_type: ChannelType,
    capability: ModelCapability,
    api_id: ChannelApiId,
    case_id: DiagnosticCaseId,
    expected_path: &str,
    upstream_response: serde_json::Value,
) {
    let upstream = MockUpstream::spawn(upstream_response).await;
    let fixture = ImageRouterFixture::new(
        database_name,
        channel_type,
        &upstream.base_url,
        ModelCapabilitySet::from_array([capability]),
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let template = build_utility_template(
        ChannelApiIdentity {
            channel_type,
            api_id,
        },
        case_id,
        fixture.requested_model(),
    )
    .unwrap();
    let outcome = execute_diagnostic_utility(
        Arc::clone(fixture.app_state()),
        DiagnosticUtilityInput {
            actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id,
            provider_id: target.provider_id,
            provider_version_id: target.provider_version_id,
            model_id: target.model_id,
            model_version_id: target.model_version_id,
            credential_id: target.credential_id,
            api: ChannelApiIdentity {
                channel_type,
                api_id,
            },
            operation: UtilityOperation {
                request_operation: cyder_domain::model_diagnostics::diagnostic_case(case_id)
                    .operation,
                downstream_protocol: template.downstream_protocol,
            },
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: template.request,
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(response.status, axum::http::StatusCode::OK);
    assert!(!response.body.is_empty());
    assert_utility_response(case_id, &response).unwrap();
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, expected_path);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_utility_diagnostics_use_native_paths_and_receipts() {
    assert_diagnostic_utility_dispatch(
        "diagnostic-newapi-embedding.sqlite",
        ChannelType::NewApi,
        ModelCapability::Embedding,
        ChannelApiId::Embeddings,
        DiagnosticCaseId::EmbeddingBasic,
        "/v1/embeddings",
        json!({
            "object":"list","model":"upstream-image-model",
            "data":[{"object":"embedding","index":0,"embedding":[0.25,-0.5]}],
            "usage":{"prompt_tokens":2,"total_tokens":2}
        }),
    )
    .await;
    assert_diagnostic_utility_dispatch(
        "diagnostic-newapi-rerank.sqlite",
        ChannelType::NewApi,
        ModelCapability::Rerank,
        ChannelApiId::Rerank,
        DiagnosticCaseId::RerankBasic,
        "/v1/rerank",
        json!({
            "results":[{"index":0,"relevance_score":0.8},{"index":1,"relevance_score":0.1}],
            "meta":{"billed_units":{"search_units":1}}
        }),
    )
    .await;
}

#[tokio::test]
async fn utility_diagnostics_use_native_embedding_rerank_and_count_tokens_paths() {
    assert_diagnostic_utility_dispatch(
        "diagnostic-utility-embedding.sqlite",
        ChannelType::Openai,
        ModelCapability::Embedding,
        ChannelApiId::Embeddings,
        DiagnosticCaseId::EmbeddingBasic,
        "/v1/embeddings",
        json!({
            "object":"list",
            "model":"upstream-image-model",
            "data":[{"object":"embedding","index":0,"embedding":[0.25,-0.5]}],
            "usage":{"prompt_tokens":2,"total_tokens":2}
        }),
    )
    .await;
    assert_diagnostic_utility_dispatch(
        "diagnostic-utility-rerank.sqlite",
        ChannelType::Siliconflow,
        ModelCapability::Rerank,
        ChannelApiId::Rerank,
        DiagnosticCaseId::RerankBasic,
        "/v1/rerank",
        json!({
            "id":"rerank-diagnostic",
            "results":[{"index":0,"document":{"text":"first"},"relevance_score":0.9}],
            "meta":{"tokens":{"input_tokens":3,"output_tokens":0},"billed_units":{"input_tokens":3,"output_tokens":0,"search_units":1}}
        }),
    )
    .await;
    assert_diagnostic_utility_dispatch(
        "diagnostic-utility-count-tokens.sqlite",
        ChannelType::Gemini,
        ModelCapability::CountTokens,
        ChannelApiId::CountTokens,
        DiagnosticCaseId::CountTokensBasic,
        "/v1beta/models/upstream-image-model:countTokens",
        json!({"totalTokens":3,"promptTokensDetails":[{"modality":"TEXT","tokenCount":3}]}),
    )
    .await;
}

#[tokio::test]
async fn newapi_chat_image_diagnostic_runs_native_nonstreaming_case() {
    let upstream = MockUpstream::spawn(json!({
        "id":"chat-image","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"done","images":[{
            "type":"image_url","image_url":{"url":"https://images.invalid/native.png"}
        }]},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "diagnostic-newapi-chat-image.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        ModelCapabilitySet::from_array([
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]),
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let input = |intent, preview_fingerprint| DiagnosticPlanInput {
        manager_id: fixture.downstream_user_id(),
        provider_id: target.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        model_id: Some(target.model_id),
        provider_credential_id: Some(target.credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: Vec::new(),
        case_ids: Vec::new(),
        api_case_selections: vec![DiagnosticApiCaseSelection {
            api_id: ChannelApiId::ChatCompletions,
            case_ids: vec![DiagnosticCaseId::ConversationImageOutput],
        }],
        preview_fingerprint,
    };
    let preview = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
            None,
        ),
    )
    .await
    .unwrap();
    assert!(preview.items[0].executable, "{:?}", preview.items);
    let prepared = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
            Some(preview.fingerprint),
        ),
    )
    .await
    .unwrap();
    let credential = fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(
            prepared.items[0].execution_credential.as_ref().unwrap(),
            fixture.downstream_user_id(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        DiagnosticRequestCancellation::new(),
    )
    .await;
    assert_eq!(
        result.status,
        cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
        "{result:?}"
    );
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["modalities"], json!(["image", "text"]));
    let record =
        RequestQueryRepository::get_request(fixture.database(), result.request_ids[0].clone())
            .await
            .unwrap();
    assert_eq!(record.record.request_source, "ADMIN_DIAGNOSTIC");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn xai_hosted_tool_diagnostic_uses_local_binding_without_wire_model() {
    use cyder_domain::{
        model::BillingScene,
        usage::observation::{IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD},
    };
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACAQMAAABIeJ9nAAAAA1BMVEX/AAAZ4gk3AAAADElEQVQI12NgYGAAAAAEAAEnNCcKAAAAAElFTkSuQmCC";
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-tool","object":"response","status":"completed","model":"upstream-image-model",
        "output":[{"type":"image_generation_call","id":"call-1","status":"completed","result":PNG}],
        "usage":{"input_tokens":2,"input_tokens_details":{"cached_tokens":0},"output_tokens":1,"output_tokens_details":{"reasoning_tokens":0},"total_tokens":3},
        "tool_usage":{"image_gen":{"images":1}}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-xai-hosted.sqlite",
        ChannelType::Xai,
        &upstream.base_url,
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("diagnostic-image-tool")
        .await;
    fixture
        .make_scenes_metered(&[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 5)])
        .await;
    fixture
        .make_model_scenes_metered(
            tool_id,
            "CNY",
            &[(BillingScene::HostedImageTool, IMAGE_OUTPUT_FINAL, 72_691)],
        )
        .await;
    let host = configure_diagnostic_target(&fixture).await;
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let tool = catalog
        .models
        .iter()
        .find(|model| model.id == tool_id)
        .unwrap();
    let input = |intent, preview_fingerprint| DiagnosticPlanInput {
        manager_id: fixture.downstream_user_id(),
        provider_id: host.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        model_id: Some(tool_id),
        provider_credential_id: Some(host.credential_id),
        reference_model_id: None,
        host_model_id: Some(host.model_id),
        api_ids: Vec::new(),
        case_ids: Vec::new(),
        api_case_selections: vec![DiagnosticApiCaseSelection {
            api_id: ChannelApiId::Responses,
            case_ids: vec![DiagnosticCaseId::HostedImageTool],
        }],
        preview_fingerprint,
    };
    let preview = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
            None,
        ),
    )
    .await
    .unwrap();
    assert!(preview.items[0].executable, "{:?}", preview.items);
    assert_eq!(preview.items[0].hosted_tool_model_id, Some(tool.id));
    let prepared = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
            Some(preview.fingerprint),
        ),
    )
    .await
    .unwrap();
    let credential = fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(
            prepared.items[0].execution_credential.as_ref().unwrap(),
            fixture.downstream_user_id(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        DiagnosticRequestCancellation::new(),
    )
    .await;
    assert_eq!(
        result.status,
        cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
        "{result:?}"
    );
    assert_eq!(result.request_ids.len(), 1);
    assert!(result.billing_confirmed);
    assert_eq!(
        result.cost_status,
        crate::proxy::model_diagnostics::runner::DiagnosticCostStatus::Complete
    );
    assert_eq!(result.unknown_cost_request_count, 0);
    assert_eq!(result.component_count, 2);
    assert_eq!(
        serde_json::to_value(&result.known_costs).unwrap(),
        json!([{"currency":"CNY","amount_picos":"72691"},{"currency":"USD","amount_picos":"10"}])
    );
    let terminal = fixture.committed_terminal(&result.request_ids[0]).await;
    let saved = terminal.input();
    assert_eq!(saved.data.primary_amount_picos.get(), 10);
    assert_eq!(saved.data.primary_usd_amount_picos.get(), 10);
    assert_eq!(saved.tools[0].amount_picos.get(), 72_691);
    assert_eq!(saved.tools[0].usd_amount_picos.get(), 10_907);
    assert_eq!(saved.tools[0].wallet_amount_picos.get(), 0);
    assert!(terminal.cost_debit_picos().is_none());
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["model"], "upstream-image-model");
    assert_eq!(sent["tools"][0]["type"], "image_generation");
    assert!(sent["tools"][0].get("model").is_none());
    let record =
        RequestQueryRepository::get_request(fixture.database(), result.request_ids[0].clone())
            .await
            .unwrap();
    assert_eq!(record.record.request_source, "ADMIN_DIAGNOSTIC");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn formal_image_diagnostics_keep_unknown_size_and_persist_receipt() {
    for (channel, name) in [
        (ChannelType::Xai, "diagnostic-xai-image.sqlite"),
        (ChannelType::NewApi, "diagnostic-newapi-image.sqlite"),
    ] {
        let upstream = MockUpstream::spawn(json!({
            "created":1,"data":[{"url":"https://images.invalid/diagnostic.png"}]
        }))
        .await;
        let fixture = ImageRouterFixture::new(
            name,
            channel,
            &upstream.base_url,
            ModelCapabilitySet::from_array([ModelCapability::ImageGeneration]),
        )
        .await;
        let target = configure_diagnostic_target(&fixture).await;
        let input = |intent, preview_fingerprint| DiagnosticPlanInput {
            manager_id: fixture.downstream_user_id(),
            provider_id: target.provider_id,
            intent,
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            model_id: Some(target.model_id),
            provider_credential_id: Some(target.credential_id),
            reference_model_id: None,
            host_model_id: None,
            api_ids: Vec::new(),
            case_ids: Vec::new(),
            api_case_selections: vec![DiagnosticApiCaseSelection {
                api_id: ChannelApiId::ImagesGenerations,
                case_ids: vec![DiagnosticCaseId::ImageGeneration],
            }],
            preview_fingerprint,
        };
        let preview = build_plan(
            fixture.app_state(),
            input(
                cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
                None,
            ),
        )
        .await
        .unwrap();
        assert!(
            preview.items[0].executable,
            "{channel:?}: {:?}",
            preview.items
        );
        let prepared = build_plan(
            fixture.app_state(),
            input(
                cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
                Some(preview.fingerprint),
            ),
        )
        .await
        .unwrap();
        let credential = fixture
            .app_state()
            .model_diagnostics()
            .authority()
            .verify(
                prepared.items[0].execution_credential.as_ref().unwrap(),
                fixture.downstream_user_id(),
                chrono::Utc::now().timestamp(),
            )
            .unwrap();
        let result = crate::proxy::model_diagnostics::runner::execute_prepared_case(
            Arc::clone(fixture.app_state()),
            DiagnosticActor::for_test(fixture.downstream_user_id()),
            credential,
            DiagnosticRequestCancellation::new(),
        )
        .await;
        assert_eq!(
            result.status,
            cyder_domain::model_diagnostics::DiagnosticExecutionStatus::Succeeded,
            "{channel:?}: {result:?}"
        );
        assert!(result.billing_confirmed);
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/v1/images/generations");
        assert_eq!(
            requests[0].headers.get("authorization").unwrap(),
            "Bearer image-provider-secret"
        );
        let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(sent["model"], "upstream-image-model");
        assert!(sent.get("size").is_none());
        assert!(sent.get("quality").is_none());
        let record =
            RequestQueryRepository::get_request(fixture.database(), result.request_ids[0].clone())
                .await
                .unwrap();
        assert_eq!(record.record.request_source, "ADMIN_DIAGNOSTIC");
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn image_diagnostics_use_native_json_and_multipart_parsers_without_downloading_urls() {
    let generation_upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.invalid/diagnostic.png"}]}),
    )
    .await;
    let generation_fixture = ImageRouterFixture::new(
        "diagnostic-image-generation.sqlite",
        ChannelType::Openai,
        &generation_upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::ImageGeneration]),
    )
    .await;
    let target = configure_diagnostic_target(&generation_fixture).await;
    let api = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ImagesGenerations,
    };
    let template = build_image_template(
        api,
        DiagnosticCaseId::ImageGeneration,
        generation_fixture.requested_model(),
    )
    .unwrap();
    assert_eq!(template.sizing, ImageSizing::ExplicitKnownSmall);
    let outcome = execute_diagnostic_images(
        Arc::clone(generation_fixture.app_state()),
        DiagnosticImagesInput {
            actor: DiagnosticActor::for_test(generation_fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: DiagnosticCaseId::ImageGeneration,
            provider_id: target.provider_id,
            provider_version_id: target.provider_version_id,
            model_id: target.model_id,
            model_version_id: target.model_version_id,
            credential_id: target.credential_id,
            api,
            operation: template.operation,
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            content_type: template.content_type,
            body: template.body,
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(
        response.status,
        axum::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert!(
        String::from_utf8_lossy(&response.body).contains("https://images.invalid/diagnostic.png")
    );
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(
        assert_images_response(&response, &receipt).unwrap().form,
        ImageResultForm::Url
    );
    let requests = generation_upstream.requests().await;
    assert_eq!(requests.len(), 1, "URL output must not trigger a download");
    assert_eq!(requests[0].path, "/v1/images/generations");
    generation_upstream.stop().await;
    generation_fixture.close().await;

    let edit_upstream =
        MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"RURJVA=="}]})).await;
    let edit_fixture = ImageRouterFixture::new(
        "diagnostic-image-edit.sqlite",
        ChannelType::Openai,
        &edit_upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::ImageEdit]),
    )
    .await;
    let target = configure_diagnostic_target(&edit_fixture).await;
    let api = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ImagesEdits,
    };
    let template = build_image_template(
        api,
        DiagnosticCaseId::ImageEdit,
        edit_fixture.requested_model(),
    )
    .unwrap();
    assert_eq!(template.sizing, ImageSizing::ExplicitKnownSmall);
    let outcome = execute_diagnostic_images(
        Arc::clone(edit_fixture.app_state()),
        DiagnosticImagesInput {
            actor: DiagnosticActor::for_test(edit_fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: DiagnosticCaseId::ImageEdit,
            provider_id: target.provider_id,
            provider_version_id: target.provider_version_id,
            model_id: target.model_id,
            model_version_id: target.model_version_id,
            credential_id: target.credential_id,
            api,
            operation: template.operation,
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            content_type: template.content_type,
            body: template.body,
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(
        response.status,
        axum::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert!(String::from_utf8_lossy(&response.body).contains("RURJVA=="));
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(
        assert_images_response(&response, &receipt).unwrap().form,
        ImageResultForm::Base64
    );
    let requests = edit_upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/edits");
    assert!(
        requests[0]
            .body
            .windows(9)
            .any(|window| window == b"image/png")
    );
    assert!(
        requests[0]
            .body
            .windows(8)
            .any(|window| window == b"\x89PNG\r\n\x1a\n")
    );
    edit_upstream.stop().await;
    edit_fixture.close().await;
}

#[tokio::test]
async fn hosted_image_tool_diagnostic_freezes_host_and_tool_as_one_request_with_two_components() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-diagnostic-tool",
        "object":"response",
        "created_at":1,
        "status":"completed",
        "model":"upstream-image-model",
        "output":[
            {"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"done"}]},
            {"type":"image_generation_call","id":"call-1","status":"completed","result":"SU1BR0U="}
        ],
        "usage":{"input_tokens":13,"input_tokens_details":{"cached_tokens":0},"output_tokens":5,"total_tokens":18},
        "tool_usage":{"image_gen":{"images":1,"image_tokens":240}}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "diagnostic-hosted-image-tool.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        ModelCapabilitySet::from_array([
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("diagnostic-image-tool")
        .await;
    let target = configure_diagnostic_target(&fixture).await;
    let outcome = execute_diagnostic_conversation(
        Arc::clone(fixture.app_state()),
        DiagnosticConversationInput {
            actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: DiagnosticCaseId::HostedImageTool,
            provider_id: target.provider_id,
            provider_version_id: target.provider_version_id,
            model_id: target.model_id,
            model_version_id: target.model_version_id,
            credential_id: target.credential_id,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id: ChannelApiId::Responses,
            },
            downstream_protocol: DownstreamProtocol::Responses,
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: json!({
                "model":fixture.requested_model(),
                "input":"draw one image",
                "tools":[{"type":"image_generation"}]
            }),
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(response.status, axum::http::StatusCode::OK);
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(receipt.cost.component_count, 2);
    assert_eq!(
        assert_conversation_image_response(
            ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id: ChannelApiId::Responses,
            },
            DiagnosticCaseId::HostedImageTool,
            &response,
            &receipt,
        )
        .unwrap(),
        ImageUsageObservation::Observed
    );
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(upstream.requests().await[0].path, "/v1/responses");
    let request = fixture.request_summary(&outcome.request_id).await;
    let detail = RequestQueryRepository::get_detail(fixture.database(), outcome.request_id.clone())
        .await
        .unwrap();
    assert_eq!(request.record.request_id, outcome.request_id);
    assert!(detail.billing.billing_profile_version_id.is_some());
    assert!(detail.tools.first().is_some());
    assert_eq!(
        detail.tools.first().and_then(|t| t.summary.model_id),
        Some(tool_id)
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn conversation_image_output_diagnostic_uses_the_native_generation_contract() {
    let upstream = MockUpstream::spawn(json!({
        "candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[
            {"text":"done"},
            {"inlineData":{"mimeType":"image/png","data":"SU1BR0U="}}
        ]}}],
        "usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":2,"totalTokenCount":6}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "diagnostic-conversation-image-output.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        ModelCapabilitySet::from_array([
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]),
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let outcome = execute_diagnostic_conversation(
        Arc::clone(fixture.app_state()),
        DiagnosticConversationInput {
            actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: DiagnosticCaseId::ConversationImageOutput,
            provider_id: target.provider_id,
            provider_version_id: target.provider_version_id,
            model_id: target.model_id,
            model_version_id: target.model_version_id,
            credential_id: target.credential_id,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id: ChannelApiId::GenerateContent,
            },
            downstream_protocol: DownstreamProtocol::Gemini,
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: json!({
                "contents":[{"role":"user","parts":[{"text":"draw"}]}],
                "generationConfig":{"responseModalities":["TEXT","IMAGE"]}
            }),
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(response.status, axum::http::StatusCode::OK);
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(
        assert_conversation_image_response(
            ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id: ChannelApiId::GenerateContent,
            },
            DiagnosticCaseId::ConversationImageOutput,
            &response,
            &receipt,
        )
        .unwrap(),
        ImageUsageObservation::Observed
    );
    assert_eq!(fixture.app_state().image_generation_admission().active(), 0);
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].path,
        "/v1beta/models/upstream-image-model:generateContent"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cancelling_an_inflight_image_diagnostic_releases_the_image_capacity_lease() {
    let started = Arc::new(tokio::sync::Notify::new());
    let upstream = MockUpstream::spawn_pending_stream(
        "application/json",
        axum::body::Bytes::from_static(b"{\"created\":1,"),
        Arc::clone(&started),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "diagnostic-image-cancel.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::ImageGeneration]),
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let cancellation = DiagnosticRequestCancellation::new();
    let cancellation_owner = cancellation.clone();
    let request = serde_json::to_vec(&json!({
        "model":fixture.requested_model(),
        "prompt":"cancel this image"
    }))
    .unwrap();
    let app_state = Arc::clone(fixture.app_state());
    let actor = DiagnosticActor::for_test(fixture.downstream_user_id());
    let task = tokio::spawn(async move {
        execute_diagnostic_images(
            app_state,
            DiagnosticImagesInput {
                actor,
                entry_kind: DiagnosticEntryKind::ModelAdvanced,
                case_id: DiagnosticCaseId::ImageGeneration,
                provider_id: target.provider_id,
                provider_version_id: target.provider_version_id,
                model_id: target.model_id,
                model_version_id: target.model_version_id,
                credential_id: target.credential_id,
                api: ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::ImagesGenerations,
                },
                operation: cyder_domain::enums::RequestOperation::ImageGeneration,
                is_stream: false,
                requested_patch_suffix: None,
                step_ordinal: 1,
                content_type: "application/json".to_string(),
                body: axum::body::Bytes::from(request),
                completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                cancellation,
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(10), started.notified())
        .await
        .expect("diagnostic should reach the owned upstream before cancellation");
    assert_eq!(fixture.app_state().image_generation_admission().active(), 1);
    assert!(cancellation_owner.cancel());
    let outcome = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("cancelled image diagnostic should not wait for upstream EOF")
        .unwrap()
        .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(response.status.as_u16(), 499);
    assert_eq!(
        outcome.completion.unwrap().request_status,
        RequestRecordStatus::Cancelled
    );
    assert_eq!(fixture.app_state().image_generation_admission().active(), 0);
    assert_eq!(upstream.requests().await.len(), 1);
    assert_disconnect_facts(&fixture, 1).await;

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn streaming_conversation_consumes_the_terminal_frame_before_returning_success() {
    let sse = concat!(
        "data: {\"id\":\"chatcmpl-stream\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"STREAM_\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-stream\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-stream\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":1,\"total_tokens\":3}}\n\n",
        "data: [DONE]\n\n"
    );
    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        axum::body::Bytes::from_static(sse.as_bytes()),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-conversation-stream.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == fixture.provider_id())
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == fixture.physical_model_id())
        .unwrap();
    let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
        fixture.database(),
        fixture.provider_id(),
    )
    .await
    .unwrap()
    .into_iter()
    .next()
    .unwrap();

    let template = build_conversation_template(
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        DiagnosticCaseId::ConversationTextStreaming,
        fixture.requested_model(),
    )
    .unwrap();
    let outcome = execute_diagnostic_conversation(
        Arc::clone(fixture.app_state()),
        DiagnosticConversationInput {
            actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: DiagnosticCaseId::ConversationTextStreaming,
            provider_id: provider.id,
            provider_version_id: provider.version_id,
            model_id: model.id,
            model_version_id: model.version_id,
            credential_id: credential.id,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            downstream_protocol: template.downstream_protocol,
            is_stream: template.is_stream,
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: template.request,
            completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            cancellation: DiagnosticRequestCancellation::new(),
        },
    )
    .await
    .unwrap();
    let response = outcome.response.unwrap();
    let assessment = assess_conversation_case(
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        DiagnosticCaseId::ConversationTextStreaming,
        Ok(&response),
    )
    .unwrap();
    assert!(assessment.incremental_stream_observed);
    assert!(assessment.terminal_observed);
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Success);
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert_eq!(upstream.requests().await.len(), 1);
    let request = RequestQueryRepository::get_request(fixture.database(), outcome.request_id)
        .await
        .unwrap();
    assert_eq!(request.record.status, "SUCCESS");
    assert!(matches!(
        request.totals.usage.status,
        Some(
            cyder_domain::request_evidence::facts::UsageStatus::FinalComplete
                | cyder_domain::request_evidence::facts::UsageStatus::FinalPartial
        )
    ));

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn vision_and_reasoning_templates_execute_with_distinct_reasoning_observation() {
    for (database_name, case_id, response, expected_reasoning) in [
        (
            "diagnostic-conversation-vision.sqlite",
            DiagnosticCaseId::ConversationVision,
            json!({
                "id":"chatcmpl-vision","object":"chat.completion","created":1,
                "model":"upstream-image-model",
                "choices":[{"index":0,"message":{"role":"assistant","content":"RED"},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":4,"completion_tokens":1,"total_tokens":5}
            }),
            ReasoningObservation::NotApplicable,
        ),
        (
            "diagnostic-conversation-reasoning.sqlite",
            DiagnosticCaseId::ConversationReasoning,
            json!({
                "id":"chatcmpl-reasoning","object":"chat.completion","created":1,
                "model":"upstream-image-model",
                "choices":[{"index":0,"message":{"role":"assistant","content":"REASONING_OK"},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":4,"completion_tokens":3,"total_tokens":7,"completion_tokens_details":{"reasoning_tokens":2}}
            }),
            ReasoningObservation::Observed,
        ),
    ] {
        let upstream = MockUpstream::spawn(response).await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            database_name,
            ChannelType::Openai,
            &upstream.base_url,
        )
        .await;
        let target = configure_diagnostic_target(&fixture).await;
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        };
        let template =
            build_conversation_template(api, case_id, fixture.requested_model()).unwrap();
        let outcome = execute_diagnostic_conversation(
            Arc::clone(fixture.app_state()),
            DiagnosticConversationInput {
                actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
                entry_kind: DiagnosticEntryKind::ModelAdvanced,
                case_id,
                provider_id: target.provider_id,
                provider_version_id: target.provider_version_id,
                model_id: target.model_id,
                model_version_id: target.model_version_id,
                credential_id: target.credential_id,
                api,
                downstream_protocol: template.downstream_protocol,
                is_stream: template.is_stream,
                requested_patch_suffix: None,
                step_ordinal: 1,
                request: template.request,
                completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                cancellation: DiagnosticRequestCancellation::new(),
            },
        )
        .await
        .unwrap();
        let response = outcome.response.unwrap();
        let assessment = assess_conversation_case(api, case_id, Ok(&response)).unwrap();
        assert_eq!(assessment.reasoning, expected_reasoning);
        assert_eq!(
            outcome.completion.unwrap().request_status,
            RequestRecordStatus::Success
        );
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        let wire: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        if case_id == DiagnosticCaseId::ConversationVision {
            assert!(wire.to_string().contains("data:image/png;base64"));
        } else {
            assert_eq!(wire["reasoning_effort"], "low");
        }

        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn request_level_cancellation_stops_an_inflight_stream_and_persists_cancelled_once() {
    let started = Arc::new(tokio::sync::Notify::new());
    let first = axum::body::Bytes::from_static(
        b"data: {\"id\":\"chatcmpl-pending\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n",
    );
    let upstream =
        MockUpstream::spawn_pending_stream("text/event-stream", first, Arc::clone(&started)).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-conversation-cancel.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == fixture.provider_id())
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == fixture.physical_model_id())
        .unwrap();
    let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
        fixture.database(),
        fixture.provider_id(),
    )
    .await
    .unwrap()
    .into_iter()
    .next()
    .unwrap();
    let cancellation = DiagnosticRequestCancellation::new();
    let cancellation_owner = cancellation.clone();
    let app_state = Arc::clone(fixture.app_state());
    let provider_id = provider.id;
    let provider_version_id = provider.version_id;
    let model_id = model.id;
    let model_version_id = model.version_id;
    let credential_id = credential.id;
    let requested_model = fixture.requested_model().to_string();
    let actor = DiagnosticActor::for_test(fixture.downstream_user_id());
    let task = tokio::spawn(async move {
        execute_diagnostic_conversation(
            app_state,
            DiagnosticConversationInput {
                actor,
                entry_kind: DiagnosticEntryKind::ModelAdvanced,
                case_id: DiagnosticCaseId::ConversationTextStreaming,
                provider_id,
                provider_version_id,
                model_id,
                model_version_id,
                credential_id,
                api: ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::ChatCompletions,
                },
                downstream_protocol: DownstreamProtocol::Openai,
                is_stream: true,
                requested_patch_suffix: None,
                step_ordinal: 1,
                request: json!({
                    "model":requested_model,
                    "messages":[{"role":"user","content":"wait"}],
                    "stream":true
                }),
                completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                cancellation,
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(10), started.notified())
        .await
        .expect("diagnostic should reach the owned upstream before cancellation");
    assert!(cancellation_owner.cancel());
    let outcome = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("cancelled diagnostic should not wait for upstream EOF")
        .unwrap()
        .unwrap();
    let response = outcome.response.unwrap();
    assert_eq!(response.status.as_u16(), 499);
    assert!(String::from_utf8_lossy(&response.body).contains("client_cancelled_error"));
    let receipt = outcome.completion.unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Cancelled);
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert_eq!(upstream.requests().await.len(), 1);
    let request = RequestQueryRepository::get_request(fixture.database(), outcome.request_id)
        .await
        .unwrap();
    assert_eq!(request.record.status, "CANCELLED");
    assert_eq!(
        fixture
            .app_state()
            .lifecycle_snapshot()
            .proxy_requests
            .active,
        0
    );
    assert_disconnect_facts(&fixture, 1).await;

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn dropping_the_execution_future_cancels_body_and_releases_lifecycle_ownership() {
    let started = Arc::new(tokio::sync::Notify::new());
    let upstream = MockUpstream::spawn_pending_stream(
        "text/event-stream",
        axum::body::Bytes::from_static(
            b"data: {\"id\":\"chatcmpl-drop\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n",
        ),
        Arc::clone(&started),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-conversation-drop.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let catalog = fixture
        .app_state()
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == fixture.provider_id())
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|model| model.id == fixture.physical_model_id())
        .unwrap();
    let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
        fixture.database(),
        fixture.provider_id(),
    )
    .await
    .unwrap()
    .into_iter()
    .next()
    .unwrap();
    let before = fixture.app_state().evidence_writer().snapshot().inserted;
    let app_state = Arc::clone(fixture.app_state());
    let provider_id = provider.id;
    let provider_version_id = provider.version_id;
    let model_id = model.id;
    let model_version_id = model.version_id;
    let credential_id = credential.id;
    let requested_model = fixture.requested_model().to_string();
    let cancellation = DiagnosticRequestCancellation::new();
    let task_cancellation = cancellation.clone();
    let actor = DiagnosticActor::for_test(fixture.downstream_user_id());
    let task = tokio::spawn(async move {
        execute_diagnostic_conversation(
            app_state,
            DiagnosticConversationInput {
                actor,
                entry_kind: DiagnosticEntryKind::ModelAdvanced,
                case_id: DiagnosticCaseId::ConversationTextStreaming,
                provider_id,
                provider_version_id,
                model_id,
                model_version_id,
                credential_id,
                api: ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::ChatCompletions,
                },
                downstream_protocol: DownstreamProtocol::Openai,
                is_stream: true,
                requested_patch_suffix: None,
                step_ordinal: 1,
                request: json!({
                    "model":requested_model,
                    "messages":[{"role":"user","content":"wait"}],
                    "stream":true
                }),
                completion_deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                cancellation: task_cancellation,
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(10), started.notified())
        .await
        .expect("diagnostic should reach the owned upstream before cancellation");
    cancellation.wait_until_response_body_ready().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let persistence_wait = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            fixture.app_state().flush_request_records().await;
            if fixture.app_state().evidence_writer().snapshot().inserted > before {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(
        persistence_wait.is_ok(),
        "detached stream cleanup should persist without waiting for upstream EOF: writer={:?}, finalizer={:?}",
        fixture.app_state().evidence_writer().snapshot(),
        fixture.app_state().evidence_finalizer().snapshot(),
    );
    assert_eq!(
        fixture.app_state().evidence_writer().snapshot().inserted,
        before + 1
    );
    let cutoff = RequestQueryRepository::capture_boundary(fixture.database())
        .await
        .unwrap()
        .unwrap();
    let requests = RequestQueryRepository::list_cursor(
        fixture.database(),
        RequestFilters::default(),
        i64::MAX,
        None,
        Some(cutoff),
        10,
    )
    .await
    .unwrap();
    assert_eq!(requests.items.len(), 1);
    assert_eq!(requests.items[0].record.status, "CANCELLED");
    assert_eq!(
        fixture
            .app_state()
            .lifecycle_snapshot()
            .proxy_requests
            .active,
        0
    );
    assert_eq!(upstream.requests().await.len(), 1);
    assert_disconnect_facts(&fixture, 1).await;

    upstream.stop().await;
    fixture.close().await;
}

async fn prepare_disconnect_case(
    fixture: &ImageRouterFixture,
    target: DiagnosticTargetIds,
    api_id: ChannelApiId,
    case_id: DiagnosticCaseId,
) -> crate::service::model_diagnostics::DiagnosticExecutionCredential {
    let input = |intent, fingerprint| DiagnosticPlanInput {
        manager_id: fixture.downstream_user_id(),
        provider_id: target.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        model_id: Some(target.model_id),
        provider_credential_id: Some(target.credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: vec![api_id],
        case_ids: vec![case_id],
        api_case_selections: Vec::new(),
        preview_fingerprint: fingerprint,
    };
    let preview = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
            None,
        ),
    )
    .await
    .unwrap();
    let prepared = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
            Some(preview.fingerprint),
        ),
    )
    .await
    .unwrap();
    let token = prepared.items[0].execution_credential.as_ref().unwrap();
    fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(
            token,
            fixture.downstream_user_id(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap()
}

async fn disconnect_http_case_when(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: crate::service::model_diagnostics::DiagnosticExecutionCredential,
    cancellation: DiagnosticRequestCancellation,
    entered: &tokio::sync::Notify,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server: tokio::task::JoinHandle<Result<(), std::io::Error>> = tokio::spawn(async move {
        let (mut connection, _) = listener.accept().await?;
        let mut request = Vec::new();
        let mut chunk = [0_u8; 512];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = connection.read(&mut chunk).await?;
            if read == 0 {
                return Ok(());
            }
            request.extend_from_slice(&chunk[..read]);
        }
        assert!(request.starts_with(b"POST /run HTTP/1.1\r\n"));
        let execution = async move {
            let _permit = app_state
                .model_diagnostics()
                .authority()
                .try_acquire()
                .expect("test request owns one global diagnostic permit");
            crate::proxy::model_diagnostics::runner::execute_prepared_case(
                app_state,
                actor,
                credential,
                cancellation,
            )
            .await
        };
        tokio::pin!(execution);
        let mut disconnect_probe = [0_u8; 1];
        tokio::select! {
            result = &mut execution => {
                let body = serde_json::to_vec(&result).unwrap();
                connection.write_all(format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                ).as_bytes()).await?;
                connection.write_all(&body).await?;
            }
            _ = connection.read(&mut disconnect_probe) => {
                // Dropping the execution future is the server-side consequence
                // of this actual loopback HTTP connection closing.
            }
        }
        Ok(())
    });
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    client
        .write_all(b"POST /run HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .expect("diagnostic should reach the explicit sequence gate");
    drop(client);
    tokio::time::timeout(Duration::from_secs(1), server)
        .await
        .expect("loopback HTTP server must observe the client disconnect")
        .unwrap()
        .unwrap();
}

async fn wait_for_disconnect_records(
    fixture: &ImageRouterFixture,
    expected_count: usize,
) -> Vec<String> {
    let result = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(cutoff) = RequestQueryRepository::capture_boundary(fixture.database())
                .await
                .unwrap()
            {
                let requests = RequestQueryRepository::list_cursor(
                    fixture.database(),
                    RequestFilters::default(),
                    i64::MAX,
                    None,
                    Some(cutoff),
                    10,
                )
                .await
                .unwrap();
                if requests.items.len() == expected_count
                    && fixture
                        .app_state()
                        .lifecycle_snapshot()
                        .proxy_requests
                        .active
                        == 0
                {
                    break requests
                        .items
                        .into_iter()
                        .map(|request| request.record.status)
                        .collect();
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    match result {
        Ok(statuses) => {
            assert_disconnect_facts(fixture, expected_count).await;
            statuses
        }
        Err(_) => panic!(
            "HTTP disconnect must settle request evidence: writer={:?}, finalizer={:?}, lifecycle={:?}",
            fixture.app_state().evidence_writer().snapshot(),
            fixture.app_state().evidence_finalizer().snapshot(),
            fixture.app_state().lifecycle_snapshot().proxy_requests,
        ),
    }
}

async fn assert_disconnect_facts(fixture: &ImageRouterFixture, expected_count: usize) {
    use cyder_domain::request_evidence::facts::{RequestSource, TransformStatus};
    fixture.app_state().flush_request_records().await;
    let records = RequestQueryRepository::list_numbered(
        fixture.database(),
        RequestFilters::default(),
        i64::MAX,
        1,
        100,
    )
    .await
    .unwrap();
    assert_eq!(records.total as usize, expected_count);
    let ledger = cyder_database::user::self_credit::UserSelfCreditRepository::transactions(
        fixture.database(),
        fixture.downstream_user_id(),
        i64::MAX,
        None,
        100,
    )
    .await
    .unwrap();
    assert!(ledger.next.is_none());
    for row in records.items {
        let terminal = fixture.committed_terminal(&row.record.request_id).await;
        let saved = terminal.input();
        assert_eq!(saved.record.request_source, RequestSource::AdminDiagnostic);
        assert_ne!(
            saved.data.request_transform_status,
            TransformStatus::Unknown
        );
        if saved.data.response_transform_status == TransformStatus::Unknown {
            // An entered stream interrupted before a reliable conclusion stays unknown.
            assert_eq!(saved.record.status, RequestRecordStatus::Cancelled);
            assert!(
                saved
                    .data
                    .diagnostic_json
                    .as_ref()
                    .unwrap()
                    .response
                    .events
                    .iter()
                    .all(|event| !matches!(
                        event.impact,
                        cyder_domain::request_evidence::facts::TransformEventImpact::SemanticLoss
                            | cyder_domain::request_evidence::facts::TransformEventImpact::Rejected
                            | cyder_domain::request_evidence::facts::TransformEventImpact::Error
                    ))
            );
        }
        assert!(terminal.cost_debit_picos().is_none());
    }
    let debits: Vec<_> = ledger
        .items
        .iter()
        .filter(|entry| entry.kind == cyder_domain::credit::CreditTransactionKind::CostDebit)
        .map(|entry| {
            assert!(entry.request_id.is_none());
            entry.amount_picos
        })
        .collect();
    assert!(debits.is_empty());
    assert_eq!(
        fixture
            .app_state()
            .user_governance()
            .snapshot(fixture.downstream_user_id())
            .await
            .unwrap()
            .current_concurrency,
        0
    );
    let authority = fixture.app_state().model_diagnostics().authority();
    let _one = authority.try_acquire().unwrap();
    let _two = authority.try_acquire().unwrap();
    let _three = authority.try_acquire().unwrap();
    assert!(authority.try_acquire().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_disconnect_cancels_non_streaming_response_wait() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let upstream = MockUpstream::spawn_pending_stream(
        "application/json",
        axum::body::Bytes::from_static(b"{\"id\":\"chatcmpl-pending\","),
        Arc::clone(&entered),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-http-non-stream-disconnect.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    fixture
        .app_state()
        .evidence_writer()
        .inject_transform_collection_failure_for_test(true);
    let credential = prepare_disconnect_case(
        &fixture,
        target,
        ChannelApiId::ChatCompletions,
        DiagnosticCaseId::ConversationTextNonStreaming,
    )
    .await;
    disconnect_http_case_when(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        DiagnosticRequestCancellation::new(),
        &entered,
    )
    .await;
    assert_eq!(
        wait_for_disconnect_records(&fixture, 1).await,
        ["CANCELLED"]
    );
    assert_eq!(upstream.requests().await.len(), 1);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_disconnect_cancels_image_generation_and_releases_capacity() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let upstream = MockUpstream::spawn_pending_stream(
        "application/json",
        axum::body::Bytes::from_static(b"{\"created\":1,"),
        Arc::clone(&entered),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "diagnostic-http-image-disconnect.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::ImageGeneration]),
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let credential = prepare_disconnect_case(
        &fixture,
        target,
        ChannelApiId::ImagesGenerations,
        DiagnosticCaseId::ImageGeneration,
    )
    .await;
    disconnect_http_case_when(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        DiagnosticRequestCancellation::new(),
        &entered,
    )
    .await;
    assert_eq!(
        wait_for_disconnect_records(&fixture, 1).await,
        ["CANCELLED"]
    );
    assert_eq!(fixture.app_state().image_generation_admission().active(), 0);
    assert_eq!(upstream.requests().await.len(), 1);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_disconnect_between_tool_steps_prevents_the_second_dispatch() {
    let first = json!({
        "id":"chatcmpl-tool-http","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{
            "id":"call-http","type":"function","function":{"name":"diagnostic_add","arguments":"{\"left\":2,\"right\":3}"}
        }]},"finish_reason":"tool_calls"}],
        "usage":{"prompt_tokens":8,"completion_tokens":4,"total_tokens":12}
    });
    let upstream = MockUpstream::spawn_sequence(vec![(
        "application/json",
        serde_json::to_vec(&first).unwrap().into(),
    )])
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-http-tool-boundary-disconnect.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let credential = prepare_disconnect_case(
        &fixture,
        target,
        ChannelApiId::ChatCompletions,
        DiagnosticCaseId::ConversationToolNonStreaming,
    )
    .await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let cancellation =
        DiagnosticRequestCancellation::with_test_gates(Some((Arc::clone(&entered), release)), None);
    disconnect_http_case_when(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        cancellation,
        &entered,
    )
    .await;
    assert_eq!(wait_for_disconnect_records(&fixture, 1).await, ["SUCCESS"]);
    assert_eq!(upstream.requests().await.len(), 1);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_disconnect_while_waiting_for_writer_receipt_preserves_success() {
    delayed_writer_disconnect(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_disconnect_with_delayed_writer_failure_keeps_graph_and_wallet_uncommitted() {
    delayed_writer_disconnect(true).await;
}

async fn delayed_writer_disconnect(writer_failure: bool) {
    let upstream = MockUpstream::spawn(json!({
        "id":"chatcmpl-writer-wait","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":0}}
    }))
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-http-writer-wait-disconnect.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    fixture
        .make_scenes_metered(&[(
            cyder_domain::model::BillingScene::Conversation,
            cyder_domain::usage::observation::TOKEN_INPUT_STANDARD,
            3_000_000,
        )])
        .await;
    let balance_before =
        cyder_database::user::UserRepository::get(fixture.database(), fixture.downstream_user_id())
            .await
            .unwrap()
            .wallet
            .amounts()
            .available();
    let target = configure_diagnostic_target(&fixture).await;
    let credential = prepare_disconnect_case(
        &fixture,
        target,
        ChannelApiId::ChatCompletions,
        DiagnosticCaseId::ConversationTextNonStreaming,
    )
    .await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let cancellation =
        DiagnosticRequestCancellation::with_test_gates(None, Some((Arc::clone(&entered), release)));
    let mut held = cyder_database::test_support::SqliteFixtureConnection::connect(
        fixture.test_database().database_url(),
    )
    .unwrap();
    if writer_failure {
        held.batch_execute("CREATE TRIGGER delayed_writer_fault BEFORE INSERT ON request_record BEGIN SELECT RAISE(ABORT,'synthetic delayed transaction failure'); END;").unwrap();
    }
    held.batch_execute("BEGIN IMMEDIATE;").unwrap();
    disconnect_http_case_when(
        Arc::clone(fixture.app_state()),
        DiagnosticActor::for_test(fixture.downstream_user_id()),
        credential,
        cancellation,
        &entered,
    )
    .await;
    assert_eq!(fixture.app_state().evidence_writer().snapshot().inserted, 0);
    held.batch_execute("COMMIT;").unwrap();
    if writer_failure {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if fixture.app_state().evidence_writer().snapshot().gap_total == 1 {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let page = RequestQueryRepository::list_numbered(
            fixture.database(),
            RequestFilters::default(),
            i64::MAX,
            1,
            10,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 0);
        assert_eq!(
            cyder_database::user::UserRepository::get(
                fixture.database(),
                fixture.downstream_user_id()
            )
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
            balance_before
        );
        let ledger = cyder_database::user::self_credit::UserSelfCreditRepository::transactions(
            fixture.database(),
            fixture.downstream_user_id(),
            i64::MAX,
            None,
            100,
        )
        .await
        .unwrap();
        assert!(
            ledger
                .items
                .iter()
                .all(|row| row.kind != cyder_domain::credit::CreditTransactionKind::CostDebit)
        );
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(
            fixture
                .app_state()
                .lifecycle_snapshot()
                .proxy_requests
                .active,
            0
        );
        held.batch_execute("DROP TRIGGER delayed_writer_fault;")
            .unwrap();
        drop(held);
        upstream.stop().await;
        fixture.close().await;
        return;
    }
    drop(held);
    assert_eq!(wait_for_disconnect_records(&fixture, 1).await, ["SUCCESS"]);
    assert_eq!(upstream.requests().await.len(), 1);
    let records = RequestQueryRepository::list_numbered(
        fixture.database(),
        RequestFilters::default(),
        i64::MAX,
        1,
        10,
    )
    .await
    .unwrap();
    assert_eq!(records.total, 1);
    let request_id = &records.items[0].record.request_id;
    let terminal = fixture.committed_terminal(request_id).await;
    let saved = terminal.input();
    assert_eq!(
        saved.record.request_source,
        cyder_domain::request_evidence::facts::RequestSource::AdminDiagnostic
    );
    assert_eq!(Some(saved.data.primary_input_tokens.get()), Some(2));
    assert_eq!(Some(saved.data.primary_output_tokens.get()), Some(1));
    assert_eq!(saved.data.primary_amount_picos.get(), 6_000_000);
    assert!(
        saved
            .data
            .accounting_flags
            .contains(cyder_domain::request_evidence::facts::AccountingFlags::COST_INCLUDED)
    );
    assert_eq!(saved.data.primary_wallet_amount_picos.get(), 0);
    let ledger = cyder_database::user::self_credit::UserSelfCreditRepository::transactions(
        fixture.database(),
        fixture.downstream_user_id(),
        i64::MAX,
        None,
        100,
    )
    .await
    .unwrap();
    assert!(ledger.next.is_none());
    let debits: Vec<_> = ledger
        .items
        .iter()
        .filter(|entry| entry.kind == cyder_domain::credit::CreditTransactionKind::CostDebit)
        .map(|entry| {
            assert!(entry.request_id.is_none());
            entry.amount_picos
        })
        .collect();
    assert!(debits.is_empty());
    assert_eq!(
        cyder_database::user::UserRepository::get(fixture.database(), fixture.downstream_user_id())
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        balance_before
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_http_disconnect_cancels_diagnostic_stream_and_releases_global_permit() {
    use axum::{Json, Router, extract::State, routing::post};
    use tokio::io::AsyncWriteExt;

    #[derive(Clone)]
    struct HttpState {
        app_state: Arc<AppState>,
        actor: DiagnosticActor,
        credential: crate::service::model_diagnostics::DiagnosticExecutionCredential,
    }

    async fn run(
        State(state): State<HttpState>,
    ) -> Json<crate::proxy::model_diagnostics::runner::DiagnosticCaseExecutionResponse> {
        let _permit = state
            .app_state
            .model_diagnostics()
            .authority()
            .try_acquire()
            .expect("test request owns one global diagnostic permit");
        Json(
            crate::proxy::model_diagnostics::runner::execute_prepared_case(
                state.app_state,
                state.actor,
                state.credential,
                DiagnosticRequestCancellation::new(),
            )
            .await,
        )
    }

    let started = Arc::new(tokio::sync::Notify::new());
    let upstream = MockUpstream::spawn_pending_stream(
        "text/event-stream",
        axum::body::Bytes::from_static(
            b"data: {\"id\":\"chatcmpl-http-drop\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n",
        ),
        Arc::clone(&started),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "diagnostic-real-http-disconnect.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
    )
    .await;
    let target = configure_diagnostic_target(&fixture).await;
    let input = |intent, fingerprint| DiagnosticPlanInput {
        manager_id: fixture.downstream_user_id(),
        provider_id: target.provider_id,
        intent,
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        model_id: Some(target.model_id),
        provider_credential_id: Some(target.credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: vec![ChannelApiId::ChatCompletions],
        case_ids: vec![DiagnosticCaseId::ConversationTextStreaming],
        api_case_selections: Vec::new(),
        preview_fingerprint: fingerprint,
    };
    let preview = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Preview,
            None,
        ),
    )
    .await
    .unwrap();
    let prepared = build_plan(
        fixture.app_state(),
        input(
            cyder_domain::model_diagnostics::DiagnosticIntent::Prepare,
            Some(preview.fingerprint),
        ),
    )
    .await
    .unwrap();
    let token = prepared.items[0].execution_credential.as_ref().unwrap();
    let credential = fixture
        .app_state()
        .model_diagnostics()
        .authority()
        .verify(
            token,
            fixture.downstream_user_id(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    let before = fixture.app_state().evidence_writer().snapshot().inserted;
    let router = Router::new()
        .route("/run", post(run))
        .with_state(HttpState {
            app_state: Arc::clone(fixture.app_state()),
            actor: DiagnosticActor::for_test(fixture.downstream_user_id()),
            credential,
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    client
        .write_all(b"POST /run HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), started.notified())
        .await
        .expect("diagnostic should reach the owned upstream before cancellation");
    drop(client);

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            fixture.app_state().flush_request_records().await;
            if fixture.app_state().evidence_writer().snapshot().inserted > before
                && fixture
                    .app_state()
                    .lifecycle_snapshot()
                    .proxy_requests
                    .active
                    == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|error|panic!("HTTP disconnect must cancel and persist without upstream EOF: {error:?}; writer={:?}; lifecycle={:?}",fixture.app_state().evidence_writer().snapshot(),fixture.app_state().lifecycle_snapshot()));
    let cutoff = RequestQueryRepository::capture_boundary(fixture.database())
        .await
        .unwrap()
        .unwrap();
    let requests = RequestQueryRepository::list_cursor(
        fixture.database(),
        RequestFilters::default(),
        i64::MAX,
        None,
        Some(cutoff),
        10,
    )
    .await
    .unwrap();
    assert_eq!(requests.items.len(), 1);
    assert_eq!(requests.items[0].record.status, "CANCELLED");
    assert_eq!(upstream.requests().await.len(), 1);
    assert_disconnect_facts(&fixture, 1).await;
    let authority = fixture.app_state().model_diagnostics().authority();
    let _one = authority.try_acquire().unwrap();
    let _two = authority.try_acquire().unwrap();
    let _three = authority.try_acquire().unwrap();
    assert!(authority.try_acquire().is_none());

    server.abort();
    let _ = server.await;
    upstream.stop().await;
    fixture.close().await;
}

#[path = "dispatch_contracts.rs"]
mod dispatch_contracts;

#[path = "execution_regression.rs"]
mod execution_regression;
