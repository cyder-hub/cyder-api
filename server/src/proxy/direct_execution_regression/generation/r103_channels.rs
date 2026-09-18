use super::*;
use cyder_domain::channel::{ChannelApiId, GenerationApiPolicy};

pub(in crate::proxy::direct_execution_regression) const APIS: [(ChannelType, ChannelApiId, &str);
    4] = [
    (
        ChannelType::Deepseek,
        ChannelApiId::ChatCompletions,
        "/chat/completions",
    ),
    (ChannelType::Deepseek, ChannelApiId::Responses, "/responses"),
    (
        ChannelType::Deepseek,
        ChannelApiId::Messages,
        "/anthropic/v1/messages",
    ),
    (
        ChannelType::Clinepass,
        ChannelApiId::ChatCompletions,
        "/api/v1/chat/completions",
    ),
];

pub(in crate::proxy::direct_execution_regression) fn native_response(
    channel: ChannelType,
    api: ChannelApiId,
) -> Value {
    let fixtures = match api {
        ChannelApiId::ChatCompletions => openai_target_fixtures(),
        ChannelApiId::Responses => responses_target_fixtures(),
        ChannelApiId::Messages => anthropic_target_fixtures(),
        _ => unreachable!(),
    };
    let mut response = fixtures[0].1.non_stream.upstream_response.clone();
    response["usage"] = match api {
        ChannelApiId::ChatCompletions => json!({
            "prompt_tokens":5,"prompt_cache_hit_tokens":0,"prompt_cache_miss_tokens":5,
            "prompt_tokens_details":{"cached_tokens":0},"completion_tokens":7,"total_tokens":12
        }),
        ChannelApiId::Responses => json!({
            "input_tokens":5,"input_tokens_details":{"cached_tokens":0},"output_tokens":7,"total_tokens":12
        }),
        ChannelApiId::Messages => {
            json!({"input_tokens":5,"cache_read_input_tokens":0,"output_tokens":7})
        }
        _ => unreachable!(),
    };
    if channel == ChannelType::Clinepass {
        json!({"data":response,"success":true})
    } else {
        response
    }
}

pub(in crate::proxy::direct_execution_regression) async fn force_api(
    router: &RouterFixture,
    channel: ChannelType,
    api: ChannelApiId,
) {
    if channel == ChannelType::Clinepass {
        router
            .update_model_upstream_name("cline-pass/matrix-model".into())
            .await
            .unwrap();
    }
    let provider = cyder_database::provider::ProviderVersionedRepository::get(
        &router.app_state.database(),
        router.provider_id,
    )
    .await
    .unwrap();
    let mut config = provider.current.channel_config.clone();
    config
        .set_generation_api_policy(
            GenerationApiPolicy::try_new(
                channel,
                api,
                channel
                    .generation_api_priority()
                    .iter()
                    .copied()
                    .filter(|candidate| *candidate != api),
            )
            .unwrap(),
        )
        .unwrap();
    router
        .app_state
        .admin()
        .provider
        .update_provider(
            router.provider_id,
            ProviderUpdateInput {
                expected_revision: provider.root.revision,
                name: provider.current.name,
                is_enabled: true,
                credential_selection_mode: provider.current.credential_selection_mode,
                channel_type: channel,
                channel_config: config,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
}

pub(in crate::proxy::direct_execution_regression) fn native_stream_events(
    api: ChannelApiId,
) -> Vec<GoldenEvent> {
    let fixtures = match api {
        ChannelApiId::ChatCompletions => openai_target_fixtures(),
        ChannelApiId::Responses => responses_target_fixtures(),
        ChannelApiId::Messages => anthropic_target_fixtures(),
        _ => unreachable!(),
    };
    let mut events = fixtures[0].1.stream.upstream_events.clone();
    let response = native_response(ChannelType::Deepseek, api);
    for event in &mut events {
        match api {
            ChannelApiId::ChatCompletions if event.data.get("usage").is_some() => {
                event.data["usage"] = response["usage"].clone()
            }
            ChannelApiId::Responses if event.data.pointer("/response/usage").is_some() => {
                event.data["response"]["usage"] = response["usage"].clone()
            }
            ChannelApiId::Messages if event.data["type"] == "message_start" => {
                event.data["message"]["usage"] =
                    json!({"input_tokens":5,"cache_read_input_tokens":0,"output_tokens":0})
            }
            ChannelApiId::Messages if event.data["type"] == "message_delta" => {
                event.data["usage"] = json!({"output_tokens":7})
            }
            _ => {}
        }
    }
    events
}

fn assert_stream_terminal(protocol: DownstreamProtocol, events: &[GoldenEvent], case: &str) {
    let count = match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(
                events.iter().filter(|e| e.data == json!("[DONE]")).count(),
                1,
                "{case}"
            );
            events
                .iter()
                .filter(|e| e.data.pointer("/choices/0/finish_reason") == Some(&json!("stop")))
                .count()
        }
        DownstreamProtocol::Responses => events
            .iter()
            .filter(|e| e.data["type"] == "response.completed")
            .count(),
        DownstreamProtocol::Anthropic => {
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e.event.as_deref() == Some("message_start"))
                    .count(),
                1,
                "{case}"
            );
            events
                .iter()
                .filter(|e| e.event.as_deref() == Some("message_stop"))
                .count()
        }
        DownstreamProtocol::Gemini => {
            assert!(events.iter().all(|e| e.data != json!("[DONE]")), "{case}");
            events
                .iter()
                .filter(|e| e.data.pointer("/candidates/0/finishReason") == Some(&json!("STOP")))
                .count()
        }
    };
    assert_eq!(count, 1, "{case}: exactly one native successful terminal");
}

pub(in crate::proxy::direct_execution_regression) async fn verify_success_cell(
    context: TestDatabase,
    channel: ChannelType,
    api: ChannelApiId,
    path: &str,
    fixture: DirectExecutionFixture,
    is_stream: bool,
    case: String,
) {
    let mut fixture = fixture;
    fixture.non_stream.upstream_response = native_response(channel, api);
    fixture.stream.upstream_events = native_stream_events(api);
    verify_success_cell_with_delivery(
        context,
        channel,
        api,
        path,
        fixture,
        is_stream,
        case,
        assert_basic_delivery,
    )
    .await;
}

pub(in crate::proxy::direct_execution_regression) fn assert_basic_delivery(
    protocol: DownstreamProtocol,
    is_stream: bool,
    downstream_bytes: &[u8],
    case: &str,
) {
    if is_stream {
        let events = parse_downstream_events(protocol, downstream_bytes);
        assert_eq!(stream_text(protocol, &events), "baseline pong", "{case}");
        assert_stream_terminal(protocol, &events, case);
        assert!(
            events
                .iter()
                .all(|event| event.data.get("success").is_none()),
            "{case}: ClinePass SSE stays flat"
        );
    } else {
        let delivered: Value = serde_json::from_slice(downstream_bytes).unwrap();
        assert!(
            delivered.get("success").is_none(),
            "{case}: platform wrapper must not reach downstream"
        );
        match protocol {
            DownstreamProtocol::Openai => assert_eq!(
                delivered.pointer("/choices/0/message/content"),
                Some(&json!("baseline pong")),
                "{case}"
            ),
            DownstreamProtocol::Responses => {
                assert_eq!(delivered["status"], "completed", "{case}");
                assert_eq!(
                    delivered.pointer("/output/0/content/0/text"),
                    Some(&json!("baseline pong")),
                    "{case}"
                );
            }
            DownstreamProtocol::Anthropic => assert_eq!(
                delivered.pointer("/content/0/text"),
                Some(&json!("baseline pong")),
                "{case}"
            ),
            DownstreamProtocol::Gemini => assert_eq!(
                delivered.pointer("/candidates/0/content/parts/0/text"),
                Some(&json!("baseline pong")),
                "{case}"
            ),
        }
        let (pointer, terminal) = match protocol {
            DownstreamProtocol::Openai => ("/choices/0/finish_reason", "stop"),
            DownstreamProtocol::Responses => ("/status", "completed"),
            DownstreamProtocol::Anthropic => ("/stop_reason", "end_turn"),
            DownstreamProtocol::Gemini => ("/candidates/0/finishReason", "STOP"),
        };
        assert_eq!(
            delivered.pointer(pointer).and_then(Value::as_str),
            Some(terminal),
            "{case}"
        );
    }
}

pub(in crate::proxy::direct_execution_regression) async fn verify_success_cell_with_delivery(
    context: TestDatabase,
    channel: ChannelType,
    api: ChannelApiId,
    path: &str,
    fixture: DirectExecutionFixture,
    is_stream: bool,
    case: String,
    verify_delivery: fn(DownstreamProtocol, bool, &[u8], &str),
) -> Value {
    verify_success_cell_with_images(
        context,
        channel,
        api,
        path,
        fixture,
        is_stream,
        case,
        verify_delivery,
        0,
    )
    .await
}

pub(in crate::proxy::direct_execution_regression) async fn verify_success_cell_with_images(
    context: TestDatabase,
    channel: ChannelType,
    api: ChannelApiId,
    path: &str,
    fixture: DirectExecutionFixture,
    is_stream: bool,
    case: String,
    verify_delivery: fn(DownstreamProtocol, bool, &[u8], &str),
    expected_images: i64,
) -> Value {
    let (upstream_bytes, upstream) = if is_stream {
        let events = fixture.stream.upstream_events.clone();
        (
            events_to_sse_bytes(&events),
            TestUpstream::spawn(ScriptedReply::Sse { events }).await,
        )
    } else {
        let response_body = fixture.non_stream.upstream_response.clone();
        (
            serde_json::to_vec(&response_body).unwrap(),
            TestUpstream::spawn_json(StatusCode::OK, response_body).await,
        )
    };
    let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
    force_api(&router, channel, api).await;
    let credit_before = configure_metered_ready_router_with_image_price(
        &router,
        "USD",
        "USD",
        "CNY",
        Some(0),
        (expected_images > 0).then_some(0),
    )
    .await;
    let request_body = if is_stream {
        &fixture.stream.downstream_request
    } else {
        &fixture.request.downstream
    };
    let response = router.send(&fixture, is_stream, request_body).await;
    if response.status() != StatusCode::OK {
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        panic!(
            "{case}: expected successful response, got {status}: {}",
            String::from_utf8_lossy(&body)
        );
    }
    let request_id = assert_downstream_request_identity(&response);
    let downstream_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    verify_delivery(fixture.protocol, is_stream, &downstream_bytes, &case);
    let record = router.wait_for_record(RequestRecordStatus::Success).await;
    assert_eq!(
        record.stream_mode,
        if is_stream {
            RequestStreamMode::Streaming
        } else {
            RequestStreamMode::NonStreaming
        },
        "{case}"
    );
    assert_eq!(
        record.upstream_outcome,
        UpstreamOutcome::Succeeded,
        "{case}"
    );
    let frozen = record
        .target
        .as_ref()
        .unwrap()
        .channel_api
        .as_ref()
        .unwrap();
    assert_eq!(frozen.identity.api().channel_type, channel);
    assert_eq!(
        frozen.identity.api().api_id,
        api,
        "{case}: forced API must survive dispatch/Writer"
    );
    assert_eq!(
        frozen
            .generation_api_policy
            .as_ref()
            .unwrap()
            .policy()
            .default_api(),
        api
    );
    assert_eq!(
        frozen.generation_selection.as_ref().unwrap().selected_api(),
        api
    );
    let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &router.app_state.database(),
        record.internal_record_id(),
    )
    .await
    .unwrap()
    .unwrap();
    usage
        .validate_for_profile(
            UsageProducerProfile::for_channel_api(&frozen.identity.api()).unwrap(),
        )
        .unwrap();
    assert_eq!(
        usage
            .meters()
            .get(UsageMeter::TokenUncachedInput)
            .quantity(),
        Some(5),
        "{case}"
    );
    assert_eq!(
        usage.meters().get(UsageMeter::TokenCacheRead).quantity(),
        Some(0),
        "{case}"
    );
    assert_eq!(
        usage.meters().get(UsageMeter::TokenOutput).quantity(),
        Some(7),
        "{case}"
    );
    assert_eq!(
        usage.meters().get(UsageMeter::RequestCount).quantity(),
        Some(1)
    );
    assert_eq!(
        usage.meters().get(UsageMeter::ImageInputCount).quantity(),
        Some(expected_images),
        "{case}: actual request images are counted independently of token usage"
    );
    let cost = CostFactRepository::load(&router.app_state.database(), record.internal_record_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        cost.fact.status(),
        RatingStatus::Rated,
        "{case}: {:?}",
        cost.fact.issues()
    );
    assert_initial_cost_evidence(&router.app_state, &record, RatingStatus::Rated, &case).await;
    assert_eq!(
        cost.fact.calculated().unwrap().amount_picos,
        12_000_000_000_000,
        "{case}"
    );
    assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
    let settlement = CreditAccountRepository::load_settlement_by_request(
        &router.app_state.database(),
        record.internal_record_id(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        settlement.status,
        cyder_domain::enums::CreditSettlementStatus::Settled,
        "{case}"
    );
    assert_eq!(
        settlement.converted_amount_picos,
        Some(84_000_000_000_000),
        "{case}"
    );
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 1, "{case}: exactly one real mock dispatch");
    assert_eq!(captured[0].path, path, "{case}");
    wait_for_artifact_success(&router.app_state, 4).await;
    let expected_upstream_bytes = upstream_bytes.clone();
    for (kind, bytes) in [
        (
            ArtifactKindV4::DownstreamRequest,
            serde_json::to_vec(&render_value(request_body, &router.requested_model())).unwrap(),
        ),
        (ArtifactKindV4::UpstreamRequest, captured[0].body.to_vec()),
        (ArtifactKindV4::UpstreamResponse, upstream_bytes),
        (
            ArtifactKindV4::DownstreamResponse,
            downstream_bytes.to_vec(),
        ),
    ] {
        assert_eq!(
            read_artifact_identity(&router.app_state, &request_id, kind)
                .await
                .as_ref(),
            bytes.as_slice(),
            "{case}: {kind:?} exact captured bytes"
        );
    }
    if is_stream {
        assert_complete_stream_response_artifacts(
            &router.app_state,
            &request_id,
            &expected_upstream_bytes,
            &downstream_bytes,
        )
        .await;
    }
    assert_artifact_runtime_released(&router.app_state, &request_id).await;
    router.wait_for_api_key_lease_release().await;
    upstream.shutdown().await;
    serde_json::from_slice(&captured[0].body).unwrap()
}

fn verify_sixteen_success_cells(is_stream: bool) {
    let mut cells = 0;
    for (channel, api, path) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            let case = format!(
                "r103-matrix-{}-{}-{downstream}-stream-{is_stream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| {
                verify_success_cell(context, channel, api, path, fixture, is_stream, case)
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}

#[test]
fn r103_sixteen_non_stream_cells_persist_financial_facts_and_exact_four_artifacts() {
    verify_sixteen_success_cells(false);
}

#[test]
fn r103_sixteen_stream_cells_persist_financial_facts_and_exact_four_artifacts() {
    verify_sixteen_success_cells(true);
}
