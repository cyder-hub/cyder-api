use super::r103_channels::{APIS, force_api, native_response, verify_success_cell_with_delivery};
use super::*;
use cyder_domain::channel::ChannelApiId;

fn schema() -> Value {
    json!({"type":"object","properties":{"k":{"type":"integer"},"data":{"type":"object","properties":{"success":{"type":"boolean"}},"required":["success"],"additionalProperties":false}},"required":["k","data"],"additionalProperties":false})
}

const ANSWER: &str = "{\"k\":1,\"data\":{\"success\":false}}";

fn schema_request(protocol: DownstreamProtocol, mut request: Value) -> Value {
    match protocol {
        DownstreamProtocol::Openai => {
            request["response_format"] = json!({"type":"json_schema","json_schema":{"name":"r103_answer","schema":schema(),"strict":true}})
        }
        DownstreamProtocol::Responses => {
            request["text"] = json!({"format":{"type":"json_schema","name":"r103_answer","schema":schema(),"strict":true}})
        }
        DownstreamProtocol::Anthropic => {
            request["output_config"] = json!({"format":{"type":"json_schema","schema":schema()}})
        }
        DownstreamProtocol::Gemini => {
            request["generationConfig"]["responseMimeType"] = json!("application/json");
            request["generationConfig"]["responseJsonSchema"] = schema();
        }
    }
    request
}

fn schema_response(channel: ChannelType, api: ChannelApiId) -> Value {
    let mut envelope = native_response(channel, api);
    let response = if channel == ChannelType::Clinepass {
        &mut envelope["data"]
    } else {
        &mut envelope
    };
    match api {
        ChannelApiId::ChatCompletions => {
            response["choices"][0]["message"]["content"] = json!(ANSWER)
        }
        ChannelApiId::Responses => response["output"][0]["content"][0]["text"] = json!(ANSWER),
        ChannelApiId::Messages => response["content"][0]["text"] = json!(ANSWER),
        _ => unreachable!(),
    }
    envelope
}

fn assert_schema_delivery(protocol: DownstreamProtocol, is_stream: bool, raw: &[u8], case: &str) {
    assert!(!is_stream);
    let body: Value = serde_json::from_slice(raw).unwrap();
    assert_eq!(
        gemini_non_stream_text(protocol, &body),
        Some(ANSWER),
        "{case}: output business JSON stays opaque"
    );
}

#[test]
fn r103_sixteen_json_schema_cells_preserve_supported_schema_or_refuse_before_dispatch() {
    let mut supported = 0;
    let mut refused = 0;
    for (channel, api, path) in APIS {
        let supports_schema = channel == ChannelType::Clinepass || api == ChannelApiId::Responses;
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            fixture.request.downstream =
                schema_request(fixture.protocol, fixture.request.downstream);
            fixture.non_stream.upstream_response = schema_response(channel, api);
            let case = format!(
                "r103-schema-{}-{}-{downstream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                if supports_schema {
                    let sent = verify_success_cell_with_delivery(
                        context,
                        channel,
                        api,
                        path,
                        fixture,
                        false,
                        case.clone(),
                        assert_schema_delivery,
                    )
                    .await;
                    let actual = match api {
                        ChannelApiId::ChatCompletions => {
                            sent.pointer("/response_format/json_schema/schema").unwrap()
                        }
                        ChannelApiId::Responses => sent.pointer("/text/format/schema").unwrap(),
                        _ => unreachable!(),
                    };
                    assert_eq!(
                        actual,
                        &schema(),
                        "{case}: exact Schema survives the real dispatch"
                    );
                } else {
                    let upstream = TestUpstream::spawn_json(
                        StatusCode::OK,
                        fixture.non_stream.upstream_response.clone(),
                    )
                    .await;
                    let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                    force_api(&router, channel, api).await;
                    configure_metered_ready_router_with_request_price(
                        &router,
                        "USD",
                        "USD",
                        "CNY",
                        Some(0),
                    )
                    .await;
                    let response = router
                        .send(&fixture, false, &fixture.request.downstream)
                        .await;
                    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case}");
                    axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .unwrap();
                    assert!(
                        upstream.requests().await.is_empty(),
                        "{case}: unsupported Schema never dispatches or retries another API"
                    );
                    let record = router.wait_for_record(RequestRecordStatus::Error).await;
                    assert_eq!(record.upstream_outcome, UpstreamOutcome::NotDispatched);
                    assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, &case)
                        .await;
                    router.wait_for_api_key_lease_release().await;
                    upstream.shutdown().await;
                }
            });
            if supports_schema {
                supported += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert_eq!((supported, refused), (8, 8));
}
