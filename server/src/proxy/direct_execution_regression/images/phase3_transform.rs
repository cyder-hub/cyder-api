use super::*;
use cyder_domain::enums::{DownstreamProtocol as D, UpstreamProtocol as U};
use cyder_domain::request_evidence::v23::TransformStatusV23 as S;
use cyder_domain::request_evidence::v24::DiagnosticUnavailableReasonV24;

fn request(protocol: D, model: &str, stream: bool) -> Value {
    match protocol {
        D::Openai => {
            json!({"model":model,"messages":[{"role":"user","content":"hello"}],"max_tokens":16,"stream":stream})
        }
        D::Responses => {
            json!({"model":model,"input":"hello","max_output_tokens":16,"store":false,"stream":stream})
        }
        D::Anthropic => {
            json!({"model":model,"messages":[{"role":"user","content":"hello"}],"max_tokens":16,"stream":stream})
        }
        D::Gemini => {
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"maxOutputTokens":16}})
        }
    }
}

fn response(protocol: U) -> Value {
    match protocol {
        U::Openai => {
            json!({"id":"chat-1","object":"chat.completion","created":1,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens_details":{"reasoning_tokens":0}}})
        }
        U::Responses => {
            json!({"id":"resp-1","object":"response","created_at":1,"status":"completed","model":"m","output":[{"type":"message","id":"msg-1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"hello","annotations":[]}]}],"store":false,"usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5,"input_tokens_details":{"cached_tokens":0},"output_tokens_details":{"reasoning_tokens":0}}})
        }
        U::Anthropic => {
            json!({"id":"msg-1","type":"message","role":"assistant","model":"m","content":[{"type":"text","text":"hello"}],"stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}})
        }
        U::Gemini => {
            json!({"responseId":"gemini-1","modelVersion":"m","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"hello"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5,"cachedContentTokenCount":0}})
        }
    }
}

async fn send(
    fixture: &ImageRouterFixture,
    protocol: D,
    body: Value,
    stream: bool,
) -> (Response<Body>, String) {
    match protocol {
        D::Openai => fixture.post_json("/openai/chat/completions", body).await,
        D::Responses => fixture.post_json("/openai/responses", body).await,
        D::Anthropic => fixture.post_json("/anthropic/messages", body).await,
        D::Gemini => {
            fixture
                .post_gemini_json(
                    &format!(
                        "/gemini/models/{}:{}",
                        fixture.requested_model(),
                        if stream {
                            "streamGenerateContent"
                        } else {
                            "generateContent"
                        }
                    ),
                    body,
                )
                .await
        }
    }
}

#[tokio::test]
async fn four_by_four_real_nonstream_calls_persist_actual_side_results() {
    for (upstream_protocol, channel, api, same) in [
        (
            U::Openai,
            ChannelType::OpenaiCompatible,
            ChannelApiId::ChatCompletions,
            D::Openai,
        ),
        (
            U::Responses,
            ChannelType::ResponsesCompatible,
            ChannelApiId::Responses,
            D::Responses,
        ),
        (
            U::Anthropic,
            ChannelType::AnthropicCompatible,
            ChannelApiId::Messages,
            D::Anthropic,
        ),
        (
            U::Gemini,
            ChannelType::GeminiCompatible,
            ChannelApiId::GenerateContent,
            D::Gemini,
        ),
    ] {
        let upstream = MockUpstream::spawn(response(upstream_protocol)).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("phase3-transform-{upstream_protocol:?}.sqlite"),
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        for downstream in [D::Openai, D::Responses, D::Anthropic, D::Gemini] {
            let (result, id) = send(
                &fixture,
                downstream,
                request(downstream, fixture.requested_model(), false),
                false,
            )
            .await;
            let (status, body) = consume(result).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "{downstream:?}->{upstream_protocol:?}: {body}"
            );
            let terminal = fixture.committed_terminal(&id).await;
            let saved = terminal.input();
            assert_eq!(saved.data.record_format_version, 24);
            assert_eq!(
                saved.data.request_transform_status,
                if downstream == same {
                    S::Passthrough
                } else {
                    S::Converted
                }
            );
            let response_expected = if downstream == same {
                S::Passthrough
            } else if upstream_protocol == U::Anthropic
                || matches!(downstream, D::Anthropic | D::Gemini)
            {
                S::Lossy
            } else {
                S::Converted
            };
            assert_eq!(
                saved.data.response_transform_status, response_expected,
                "{upstream_protocol:?}->{downstream:?}: {:?}",
                saved.data.diagnostic_json
            );
            assert_eq!(
                saved.record.status,
                cyder_domain::enums::RequestRecordStatus::Success
            );
            assert!(saved.data.diagnostic_json.is_some());
            assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
        }
        assert_eq!(upstream.requests().await.len(), 4);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn collection_fault_preserves_real_dispatch_response_pricing_and_exact_debit() {
    let upstream = MockUpstream::spawn(response(U::Openai)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-fault.sqlite",
        ChannelType::OpenaiCompatible,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    fixture
        .make_scenes_metered(&[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 3_000_000)])
        .await;
    let mut delivered = None;
    for fail in [false, true] {
        fixture
            .app_state
            .evidence_writer()
            .inject_transform_collection_failure_for_test(fail);
        let (result, id) = send(
            &fixture,
            D::Openai,
            request(D::Openai, fixture.requested_model(), false),
            false,
        )
        .await;
        let (status, body) = consume(result).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if let Some(previous) = &delivered {
            assert_eq!(&body, previous);
        } else {
            delivered = Some(body);
        }
        let terminal = fixture.committed_terminal(&id).await;
        let saved = terminal.input();
        assert_eq!(
            (
                saved.data.request_transform_status,
                saved.data.response_transform_status
            ),
            (S::Passthrough, S::Passthrough)
        );
        assert_eq!(saved.data.primary_amount_picos.get(), 9_000_000);
        assert!(
            saved
                .data
                .accounting_flags
                .contains(cyder_domain::request_evidence::v24::AccountingFlagsV24::COST_INCLUDED)
        );
        assert_eq!(saved.data.primary_wallet_amount_picos.get(), 9_000_000);
        assert_eq!(
            super::accounting::native_debits(&fixture, &id).await,
            vec![-9_000_000]
        );
        let diagnostic = saved.data.diagnostic_json.as_ref().unwrap();
        for side in [&diagnostic.request, &diagnostic.response] {
            assert_eq!(
                side.unavailable_reason,
                fail.then_some(DiagnosticUnavailableReasonV24::CollectionFailed)
            );
        }
        assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
    }
    assert_eq!(upstream.requests().await.len(), 2);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn upstream_http_failure_cannot_erase_completed_request_or_enter_response_conversion() {
    let upstream = MockUpstream::spawn_raw_status(
        StatusCode::SERVICE_UNAVAILABLE,
        "application/json",
        Bytes::from_static(b"{\"error\":{\"message\":\"synthetic failure\"}}"),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-http-failure.sqlite",
        ChannelType::OpenaiCompatible,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (result, id) = send(
        &fixture,
        D::Anthropic,
        request(D::Anthropic, fixture.requested_model(), false),
        false,
    )
    .await;
    let (status, _) = consume(result).await;
    assert!(status.is_server_error());
    let terminal = fixture.committed_terminal(&id).await;
    assert_eq!(
        (
            terminal.input().data.request_transform_status,
            terminal.input().data.response_transform_status
        ),
        (S::Converted, S::NotExecuted)
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn rejected_request_and_invalid_upstream_response_keep_actual_failures() {
    let upstream = MockUpstream::spawn(json!({"choices":"invalid"})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-reject-error.sqlite",
        ChannelType::OpenaiCompatible,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let rejected = json!({"model":fixture.requested_model(),"contents":[{"role":"alien","parts":[{"text":"hello"}]}]});
    let (result, id) = send(&fixture, D::Gemini, rejected, false).await;
    let (status, _) = consume(result).await;
    assert!(status.is_client_error());
    let terminal = fixture.committed_terminal(&id).await;
    assert_eq!(
        (
            terminal.input().data.request_transform_status,
            terminal.input().data.response_transform_status
        ),
        (S::Rejected, S::NotExecuted)
    );
    assert!(upstream.requests().await.is_empty());
    let (result, id) = send(
        &fixture,
        D::Anthropic,
        request(D::Anthropic, fixture.requested_model(), false),
        false,
    )
    .await;
    let (status, _) = consume(result).await;
    assert!(status.is_server_error());
    let terminal = fixture.committed_terminal(&id).await;
    assert_eq!(
        (
            terminal.input().data.request_transform_status,
            terminal.input().data.response_transform_status
        ),
        (S::Converted, S::Error)
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

fn stream_response(protocol: U) -> Bytes {
    let frames = match protocol {
        U::Openai => vec![
            json!({"id":"chat-1","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"hello"},"finish_reason":null}]}),
            json!({"id":"chat-1","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5,"prompt_tokens_details":{"cached_tokens":0}}}),
        ],
        U::Responses => {
            return Bytes::from_static(include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../crates/transform/src/transform/testdata/r104_r107/openrouter-responses-stream.sse"
            )));
        }
        U::Anthropic => vec![
            json!({"type":"message_start","message":{"id":"msg-1","type":"message","role":"assistant","model":"m","content":[],"stop_reason":null,"usage":{"input_tokens":3,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hello"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":2}}),
            json!({"type":"message_stop"}),
        ],
        U::Gemini => vec![
            json!({"responseId":"gemini-1","modelVersion":"m","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"hello"}]}}]}),
            json!({"responseId":"gemini-1","modelVersion":"m","candidates":[{"index":0,"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5,"cachedContentTokenCount":0}}),
        ],
    };
    let mut body = frames
        .into_iter()
        .map(|frame| format!("data: {frame}\n\n"))
        .collect::<String>();
    if protocol == U::Openai {
        body.push_str("data: [DONE]\n\n");
    }
    Bytes::from(body)
}

#[tokio::test]
async fn real_stream_retains_all_256_significant_losses_without_legacy_fact_caps() {
    let mut frames = String::new();
    for n in 0..256 {
        frames.push_str(&format!("data: {}\n\n", json!({"responseId":"many-losses","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"thinking","thought":true,"thoughtSignature":format!("private-signature-{n}")},{"text":"answer"}]}}]})));
    }
    frames.push_str(&format!("data: {}\n\n", json!({"responseId":"many-losses","candidates":[{"index":0,"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":256,"totalTokenCount":259}})));
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(frames)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-256-native-losses.sqlite",
        ChannelType::GeminiCompatible,
        ChannelApiId::GenerateContent,
        &upstream.base_url,
    )
    .await;
    let (result, id) = send(
        &fixture,
        D::Openai,
        request(D::Openai, fixture.requested_model(), true),
        true,
    )
    .await;
    let (status, _) = consume(result).await;
    assert_eq!(status, StatusCode::OK);
    let terminal = fixture.committed_terminal(&id).await;
    let saved = terminal.input();
    assert_eq!(saved.data.request_transform_status, S::Converted);
    assert_eq!(saved.data.response_transform_status, S::Lossy);
    let diagnostic = saved.data.diagnostic_json.as_ref().unwrap();
    let losses: u64 = diagnostic
        .response
        .events
        .iter()
        .filter(|event| {
            event.reason_code
                == cyder_domain::request_evidence::TransformReasonCode::ThoughtSignatureNotPortable
        })
        .map(|event| event.occurrence_count.get())
        .sum();
    assert_eq!(
        losses, 256,
        "actual stream -> collector -> Evidence -> Writer -> SQL retains every significant action"
    );
    assert!(
        !serde_json::to_string(diagnostic)
            .unwrap()
            .contains("private-signature")
    );
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn four_by_four_real_stream_calls_persist_actual_stream_completion() {
    for (upstream_protocol, channel, api, same) in [
        (
            U::Openai,
            ChannelType::OpenaiCompatible,
            ChannelApiId::ChatCompletions,
            D::Openai,
        ),
        (
            U::Responses,
            ChannelType::ResponsesCompatible,
            ChannelApiId::Responses,
            D::Responses,
        ),
        (
            U::Anthropic,
            ChannelType::AnthropicCompatible,
            ChannelApiId::Messages,
            D::Anthropic,
        ),
        (
            U::Gemini,
            ChannelType::GeminiCompatible,
            ChannelApiId::GenerateContent,
            D::Gemini,
        ),
    ] {
        let upstream =
            MockUpstream::spawn_raw("text/event-stream", stream_response(upstream_protocol)).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("phase3-transform-stream-{upstream_protocol:?}.sqlite"),
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        for downstream in [D::Openai, D::Responses, D::Anthropic, D::Gemini] {
            let (result, id) = send(
                &fixture,
                downstream,
                request(downstream, fixture.requested_model(), true),
                true,
            )
            .await;
            assert_eq!(result.status(), StatusCode::OK);
            let body = axum::body::to_bytes(result.into_body(), 1024 * 1024)
                .await
                .unwrap();
            assert!(!body.is_empty());
            let terminal = fixture.committed_terminal(&id).await;
            let saved = terminal.input();
            assert_eq!(
                saved.record.status,
                cyder_domain::enums::RequestRecordStatus::Success,
                "{upstream_protocol:?}->{downstream:?}: {}",
                String::from_utf8_lossy(&body)
            );
            let expected = if downstream == same {
                S::Passthrough
            } else {
                S::Converted
            };
            assert_eq!(
                (
                    saved.data.request_transform_status,
                    saved.data.response_transform_status
                ),
                (expected, expected),
                "{upstream_protocol:?}->{downstream:?}: {:?}",
                saved.data.diagnostic_json
            );
            assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
        }
        assert_eq!(upstream.requests().await.len(), 4);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn actual_response_loss_survives_downstream_disconnect() {
    let started = Arc::new(tokio::sync::Notify::new());
    let first = Bytes::from(format!(
        "data: {}\n\n",
        json!({"responseId":"gemini-loss","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"thinking","thought":true,"thoughtSignature":"private-signature"},{"text":"answer"}]}}]})
    ));
    let upstream = MockUpstream::spawn_pending_stream("text/event-stream", first, started).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-disconnect-loss.sqlite",
        ChannelType::GeminiCompatible,
        ChannelApiId::GenerateContent,
        &upstream.base_url,
    )
    .await;
    let (result, id) = send(
        &fixture,
        D::Openai,
        request(D::Openai, fixture.requested_model(), true),
        true,
    )
    .await;
    assert_eq!(result.status(), StatusCode::OK);
    let mut body = result.into_body().into_data_stream();
    let first = tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!first.is_empty());
    drop(body);
    let terminal = fixture.committed_terminal(&id).await;
    let saved = terminal.input();
    assert_eq!(
        saved.record.status,
        cyder_domain::enums::RequestRecordStatus::Cancelled
    );
    assert_eq!(
        (
            saved.data.request_transform_status,
            saved.data.response_transform_status
        ),
        (S::Converted, S::Lossy)
    );
    let diagnostic = saved.data.diagnostic_json.as_ref().unwrap();
    assert!(diagnostic.response.events.iter().any(|event|event.reason_code==cyder_domain::request_evidence::TransformReasonCode::ThoughtSignatureNotPortable));
    assert!(
        !serde_json::to_string(diagnostic)
            .unwrap()
            .contains("private-signature")
    );
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn diagnostic_plan_observation_failure_preserves_real_target_proof_and_native_source() {
    use crate::proxy::runtime::route_resolver::{
        DiagnosticExecutionTargetInput, ExecutionPlanBuildError, build_diagnostic_execution_plan,
        resolve_diagnostic_execution_target,
    };
    use crate::service::request_evidence::{
        RequestApiKeyIdentity, RequestEvidenceHandle, RequestEvidenceStart,
    };
    use cyder_domain::{
        enums::{
            ExecutionStage, ProxyErrorCode, RequestOperation, RequestRecordStatus,
            RequestStreamMode, ResponseVisibility,
        },
        model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
        request_evidence::{ErrorFacts, v23::RequestSourceV23},
    };
    let upstream = MockUpstream::spawn(response(U::Openai)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-diagnostic-plan.sqlite",
        ChannelType::OpenaiCompatible,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let catalog = fixture
        .app_state
        .catalog()
        .get_models_catalog()
        .await
        .unwrap();
    let provider = catalog
        .providers
        .iter()
        .find(|p| p.id == fixture.provider_id)
        .unwrap();
    let model = catalog
        .models
        .iter()
        .find(|m| m.id == fixture.physical_model_id)
        .unwrap();
    let credentials =
        cyder_database::provider::ProviderApiKeyRepository::list_summaries_by_provider_id(
            fixture.database(),
            fixture.provider_id,
        )
        .await
        .unwrap();
    let credential_id = credentials[0].id;
    let key = cyder_database::api_key::ApiKeyRepository::get_by_id(
        fixture.database(),
        fixture.downstream_key_id,
    )
    .await
    .unwrap();
    let user = cyder_database::user::UserRepository::get_root(
        fixture.database(),
        fixture.downstream_user_id,
    )
    .await
    .unwrap();
    let target_input = |provider_version_id| DiagnosticExecutionTargetInput {
        entry_kind: DiagnosticEntryKind::ModelQuick,
        case_id: DiagnosticCaseId::ConversationTextNonStreaming,
        provider_id: provider.id,
        provider_version_id,
        model_id: model.id,
        model_version_id: model.version_id,
        credential_id,
        api: cyder_domain::channel::ChannelApiIdentity {
            channel_type: ChannelType::OpenaiCompatible,
            api_id: ChannelApiId::ChatCompletions,
        },
        is_stream: false,
        requested_patch_suffix: None,
    };
    assert!(matches!(
        resolve_diagnostic_execution_target(
            &fixture.app_state,
            target_input(provider.version_id + 1)
        )
        .await,
        Err(ExecutionPlanBuildError::TargetInvariant(_))
    ));
    let access = fixture
        .app_state
        .user_model_access()
        .trusted_lease()
        .await
        .unwrap();
    for fail in [false, true] {
        let resolved = resolve_diagnostic_execution_target(
            &fixture.app_state,
            target_input(provider.version_id),
        )
        .await
        .unwrap();
        let request_id = uuid::Uuid::new_v4().to_string();
        let evidence = RequestEvidenceHandle::try_new(
            Arc::clone(fixture.app_state.evidence_writer()),
            RequestEvidenceStart {
                request_id: request_id.clone(),
                observation: crate::logging::RequestObservationContext::for_test(&request_id),
                client_request_id: None,
                api_key: RequestApiKeyIdentity::Current {
                    id: key.id,
                    credential_id: key.credential_id,
                    name: key.name.clone(),
                    key_mask: key.key_mask.clone(),
                },
                user_identity: Some(user.identity()),
                client_ip: None,
                operation: RequestOperation::Conversation,
                downstream_protocol: D::Openai,
                stream_mode: RequestStreamMode::NonStreaming,
                downstream_method: "POST".into(),
                downstream_request_url: None,
                received_at: chrono::Utc::now().timestamp_millis(),
                received_instant: Instant::now(),
            },
        )
        .unwrap();
        assert!(
            !evidence.mark_diagnostic_request(
                &cyder_domain::request_evidence::RequestRecordId::parse(
                    uuid::Uuid::new_v4().to_string()
                )
                .unwrap(),
                resolved.proof()
            )
        );
        assert!(evidence.mark_diagnostic_request(&evidence.request_record_id(), resolved.proof()));
        assert!(!evidence.mark_diagnostic_request(&evidence.request_record_id(), resolved.proof()));
        fixture
            .app_state
            .evidence_writer()
            .inject_transform_collection_failure_for_test(fail);
        let plan = build_diagnostic_execution_plan(
            &fixture.app_state,
            &access,
            user.id(),
            &evidence,
            resolved,
            D::Openai,
            Some(&request(D::Openai, fixture.requested_model(), false)),
        )
        .unwrap();
        assert_eq!(plan.operation, RequestOperation::Conversation);
        evidence
            .finish_cancelled_async(
                ExecutionStage::Transform,
                ResponseVisibility::NotVisible,
                ErrorFacts::try_new(
                    ProxyErrorCode::ClientCancelledError,
                    499,
                    None,
                    None,
                    "Synthetic cancellation before dispatch",
                )
                .unwrap(),
            )
            .await;
        let terminal = fixture.committed_terminal(&request_id).await;
        let saved = terminal.input();
        assert_eq!(
            saved.record.request_source,
            RequestSourceV23::AdminDiagnostic
        );
        assert_eq!(saved.record.status, RequestRecordStatus::Cancelled);
        assert_eq!(
            saved.record.provider_version_id.map(|id| id.get()),
            Some(provider.version_id)
        );
        assert_eq!(
            saved.record.model_version_id.map(|id| id.get()),
            Some(model.version_id)
        );
        assert_eq!(
            (
                saved.data.request_transform_status,
                saved.data.response_transform_status
            ),
            (S::Passthrough, S::NotExecuted)
        );
        assert_eq!(
            saved
                .data
                .diagnostic_json
                .as_ref()
                .unwrap()
                .request
                .unavailable_reason,
            fail.then_some(DiagnosticUnavailableReasonV24::CollectionFailed)
        );
        assert_eq!(saved.data.primary_wallet_amount_picos.get(), 0);
        assert!(
            super::accounting::native_debits(&fixture, &request_id)
                .await
                .is_empty()
        );
    }
    assert!(
        upstream.requests().await.is_empty(),
        "plan verification never dispatches"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn real_first_byte_timeout_preserves_completed_request_and_unentered_response() {
    for stream in [false, true] {
        let upstream = MockUpstream::spawn_pending_stream(
            if stream {
                "text/event-stream"
            } else {
                "application/json"
            },
            Bytes::new(),
            Arc::new(tokio::sync::Notify::new()),
        )
        .await;
        let mut fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("phase3-transform-timeout-{stream}.sqlite"),
            ChannelType::OpenaiCompatible,
            ChannelApiId::ChatCompletions,
            &upstream.base_url,
        )
        .await;
        // Existing instance-owned test seam permits a one-second timer without changing config validation.
        let mut local = fixture.app_state.as_ref().clone();
        *local.infra_mut_for_test() = Arc::new(
            crate::service::infra::AppInfra::new_with_unvalidated_proxy_request_for_test(
                crate::config::OutboundHttpConfig::default(),
                crate::config::ProxyRequestConfig {
                    timeouts: crate::config::ProxyTimeoutConfig {
                        request_send_seconds: 5,
                        first_byte_seconds: 1,
                        response_idle_seconds: 1,
                        total_seconds: 5,
                    },
                    ..Default::default()
                },
            ),
        );
        local
            .infra()
            .set_provider_url_rewrite_for_test("https://r102-images.example", &upstream.base_url);
        fixture.app_state = Arc::new(local);
        let (result, id) = send(
            &fixture,
            D::Anthropic,
            request(D::Anthropic, fixture.requested_model(), stream),
            stream,
        )
        .await;
        assert_eq!(
            result.status(),
            if stream {
                StatusCode::OK
            } else {
                StatusCode::GATEWAY_TIMEOUT
            }
        );
        let delivered = axum::body::to_bytes(result.into_body(), 1024 * 1024).await;
        if stream {
            assert!(
                delivered.is_err(),
                "the existing stream transport terminates its body on timeout"
            );
        } else {
            assert!(!delivered.unwrap().is_empty());
        }
        let terminal = fixture.committed_terminal(&id).await;
        let saved = terminal.input();
        assert_eq!(
            saved.record.status,
            cyder_domain::enums::RequestRecordStatus::Error
        );
        assert_eq!(
            saved.record.error_code,
            Some(cyder_domain::enums::ProxyErrorCode::UpstreamTimeoutError)
        );
        assert_eq!(
            (
                saved.data.request_transform_status,
                saved.data.response_transform_status
            ),
            (S::Converted, S::NotExecuted)
        );
        assert!(saved.record.upstream_request_sent_after_ms.is_some());
        assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn actual_sse_decode_error_records_response_error_without_changing_failure_delivery() {
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(b"data: \xff\n\n")).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "phase3-transform-sse-decode-error.sqlite",
        ChannelType::OpenaiCompatible,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (result, id) = send(
        &fixture,
        D::Anthropic,
        request(D::Anthropic, fixture.requested_model(), true),
        true,
    )
    .await;
    assert_eq!(result.status(), StatusCode::OK);
    let error = axum::body::to_bytes(result.into_body(), 1024 * 1024)
        .await
        .expect_err("the existing parser failure terminates the response body");
    assert!(format!("{error:?}").contains("SSE stream contains invalid UTF-8"));
    let terminal = fixture.committed_terminal(&id).await;
    let saved = terminal.input();
    assert_eq!(
        saved.record.status,
        cyder_domain::enums::RequestRecordStatus::Error
    );
    assert_eq!(
        saved.record.error_code,
        Some(cyder_domain::enums::ProxyErrorCode::UpstreamResponseError)
    );
    assert_eq!(
        (
            saved.data.request_transform_status,
            saved.data.response_transform_status
        ),
        (S::Converted, S::Error)
    );
    assert!(
        saved
            .data
            .diagnostic_json
            .as_ref()
            .unwrap()
            .response
            .events
            .iter()
            .any(|event| event.reason_code
                == cyder_domain::request_evidence::TransformReasonCode::SourceDecodeFailed)
    );
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(fixture.app_state.evidence_writer().snapshot().gap_total, 0);
    upstream.stop().await;
    fixture.close().await;
}
