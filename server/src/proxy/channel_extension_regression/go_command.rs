use super::*;
use cyder_domain::channel::{ChannelConfig, GenerationApiPolicy};

const ENTRIES: [(ChannelType, ChannelApiId); 7] = [
    (ChannelType::OpencodeGo, ChannelApiId::ChatCompletions),
    (ChannelType::OpencodeGo, ChannelApiId::Responses),
    (ChannelType::OpencodeGo, ChannelApiId::Messages),
    (ChannelType::OpencodeGo, ChannelApiId::GenerateContent),
    (ChannelType::CommandCode, ChannelApiId::ChatCompletions),
    (ChannelType::CommandCode, ChannelApiId::Responses),
    (ChannelType::CommandCode, ChannelApiId::Messages),
];
const PROTOCOLS: [DownstreamProtocol; 4] = [
    DownstreamProtocol::Openai,
    DownstreamProtocol::Responses,
    DownstreamProtocol::Anthropic,
    DownstreamProtocol::Gemini,
];

async fn session_request(
    fixture: &ImageRouterFixture,
    key: &str,
    client: Option<&str>,
) -> (axum::response::Response, String) {
    use axum::{
        body::Body,
        http::{HeaderMap, HeaderValue, Method},
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {key}")).unwrap(),
    );
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    headers.insert("user-agent", HeaderValue::from_static("ordinary-client"));
    headers.insert("x-another-session", HeaderValue::from_static("keep-other"));
    if let Some(client) = client {
        headers.append("x-opencode-session", HeaderValue::from_str(client).unwrap());
        headers.append(
            axum::http::header::HeaderName::from_bytes(b"X-OpenCode-Session").unwrap(),
            HeaderValue::from_str(client).unwrap(),
        );
    }
    fixture.request(Method::POST,"/openai/v1/chat/completions",headers,Body::from(serde_json::to_vec(&json!({"model":fixture.requested_model(),"messages":[{"role":"user","content":"hi"}]})).unwrap())).await
}

async fn session_patch(
    fixture: &ImageRouterFixture,
    operation: cyder_domain::enums::RequestPatchOperation,
) {
    use cyder_domain::{
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
    };
    fixture
        .app_state()
        .admin()
        .request_patch
        .create_variant(
            fixture.provider_id(),
            None,
            RequestPatchVariantInput {
                provider_id: fixture.provider_id(),
                request_contract: ApiRequestContractId::ChatCompletions,
                model_id: None,
                suffix: None,
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "X-OpenCode-Session".into(),
                    operation,
                    value_json: (operation == RequestPatchOperation::Set)
                        .then(|| Some(json!("patch-c"))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
}

#[tokio::test]
async fn go_command_fixed_session_overrides_patch_set_remove_and_duplicates_only_for_configured_go()
{
    use cyder_domain::enums::RequestPatchOperation::{Remove, Set};
    for channel in [
        ChannelType::OpencodeGo,
        ChannelType::OpencodeZen,
        ChannelType::CommandCode,
    ] {
        for (fixed, patch, client) in [
            (true, None, None),
            (true, Some(Set), Some("client-b")),
            (true, Some(Remove), Some("client-b")),
            (false, None, Some("client-b")),
            (false, Some(Set), Some("client-b")),
            (false, Some(Remove), Some("client-b")),
            (false, None, None),
        ] {
            let upstream =
                MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "go-command-session.db",
                channel,
                ChannelApiId::ChatCompletions,
                &upstream.base_url,
            )
            .await;
            if channel == ChannelType::OpencodeGo && fixed {
                fixture
                    .update_channel_config(|c| {
                        let ChannelConfig::OpencodeGo(c) = c else {
                            unreachable!()
                        };
                        c.options.fixed_session_id = Some("fixed-a".into());
                    })
                    .await;
            }
            if let Some(patch) = patch {
                session_patch(&fixture, patch).await;
            }
            let second = fixture.issue_user_key("second-session-key").await;
            for key in [fixture.downstream_key(), second.api_key.as_str()] {
                let (response, id) = session_request(&fixture, key, client).await;
                let (status, body) = consume(response).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{channel:?}/{fixed}/{patch:?}: {body}"
                );
                fixture
                    .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
                    .await;
            }
            let expected = if channel == ChannelType::OpencodeGo && fixed {
                Some("fixed-a")
            } else {
                match patch {
                    Some(Set) => Some("patch-c"),
                    Some(Remove) => None,
                    None => client,
                }
            };
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 2);
            for request in requests {
                assert_eq!(
                    request
                        .headers
                        .get("x-opencode-session")
                        .map(|s| s.to_str().unwrap()),
                    expected
                );
                assert_eq!(
                    request.headers.get_all("x-opencode-session").iter().count(),
                    usize::from(expected.is_some())
                );
                assert_eq!(
                    request.headers.get("user-agent").unwrap(),
                    "ordinary-client"
                );
                assert_eq!(
                    request.headers.get("x-another-session").unwrap(),
                    "keep-other"
                );
            }
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

fn path(channel: ChannelType, api: ChannelApiId, stream: bool) -> String {
    let suffix = match api {
        ChannelApiId::ChatCompletions => "chat/completions",
        ChannelApiId::Responses => "responses",
        ChannelApiId::Messages => "messages",
        ChannelApiId::GenerateContent => {
            if stream {
                "models/upstream-image-model:streamGenerateContent"
            } else {
                "models/upstream-image-model:generateContent"
            }
        }
        _ => unreachable!(),
    };
    let root = match (channel, api) {
        (ChannelType::OpencodeGo, ChannelApiId::ChatCompletions | ChannelApiId::Responses) => {
            "/openai/v1"
        }
        (ChannelType::OpencodeGo, ChannelApiId::Messages) => "/anthropic/v1",
        (ChannelType::OpencodeGo, ChannelApiId::GenerateContent) => "/google/v1beta",
        (ChannelType::CommandCode, _) => "/provider/v1",
        _ => unreachable!(),
    };
    format!("{root}/{suffix}")
}
pub(super) fn assert_text_and_terminal(protocol: DownstreamProtocol, stream: bool, body: &Value) {
    if stream {
        let raw = body["raw"].as_str().expect("stream body");
        let frames = raw
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|data| serde_json::from_str::<Value>(data).ok())
            .collect::<Vec<_>>();
        let text = frames
            .iter()
            .filter_map(|frame| match protocol {
                DownstreamProtocol::Openai => frame["choices"][0]["delta"]["content"].as_str(),
                DownstreamProtocol::Responses => (frame["type"] == "response.output_text.delta")
                    .then(|| frame["delta"].as_str())
                    .flatten(),
                DownstreamProtocol::Anthropic => (frame["type"] == "content_block_delta")
                    .then(|| frame["delta"]["text"].as_str())
                    .flatten(),
                DownstreamProtocol::Gemini => {
                    frame["candidates"][0]["content"]["parts"][0]["text"].as_str()
                }
            })
            .collect::<String>();
        assert_eq!(text, "ok", "{protocol:?}: {raw}");
        let terminals = match protocol {
            DownstreamProtocol::Openai => {
                raw.lines().filter(|line| *line == "data: [DONE]").count()
            }
            DownstreamProtocol::Responses => frames
                .iter()
                .filter(|frame| frame["type"] == "response.completed")
                .count(),
            DownstreamProtocol::Anthropic => frames
                .iter()
                .filter(|frame| frame["type"] == "message_stop")
                .count(),
            DownstreamProtocol::Gemini => frames
                .iter()
                .filter(|frame| frame["candidates"][0]["finishReason"] == "STOP")
                .count(),
        };
        assert_eq!(terminals, 1, "{protocol:?}: {raw}");
    } else {
        let text = match protocol {
            DownstreamProtocol::Openai => &body["choices"][0]["message"]["content"],
            DownstreamProtocol::Responses => &body["output"][0]["content"][0]["text"],
            DownstreamProtocol::Anthropic => &body["content"][0]["text"],
            DownstreamProtocol::Gemini => &body["candidates"][0]["content"]["parts"][0]["text"],
        };
        assert_eq!(text, "ok", "{protocol:?}: {body}");
    }
}

fn native_protocol(api: ChannelApiId) -> DownstreamProtocol {
    match api {
        ChannelApiId::ChatCompletions => DownstreamProtocol::Openai,
        ChannelApiId::Responses => DownstreamProtocol::Responses,
        ChannelApiId::Messages => DownstreamProtocol::Anthropic,
        ChannelApiId::GenerateContent => DownstreamProtocol::Gemini,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn go_command_http_and_200_error_envelopes_keep_one_dispatch_and_failed_native() {
    for (channel, api) in ENTRIES {
        for status in [
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::OK,
        ] {
            let error_body = if status == StatusCode::BAD_REQUEST {
                Bytes::from_static(br#"{"error":{"code":"model_not_supported","message":"synthetic model does not support this entry"}}"#)
            } else {
                Bytes::from_static(CHAT_ERROR_JSON)
            };
            let upstream =
                MockUpstream::spawn_raw_status(status, "application/json", error_body).await;
            let fixture = if api == ChannelApiId::ChatCompletions {
                ImageRouterFixture::new_for_default_conversation(
                    "go-command-errors.db",
                    channel,
                    &upstream.base_url,
                )
                .await
            } else {
                ImageRouterFixture::new_for_conversation_api(
                    "go-command-errors.db",
                    channel,
                    api,
                    &upstream.base_url,
                )
                .await
            };
            let (response, id) =
                dispatch_public_conversation(&fixture, native_protocol(api), false).await;
            let (actual, body) = consume(response).await;
            assert_eq!(
                actual.is_success(),
                status == StatusCode::OK,
                "{channel:?}/{api:?}/{status}: {body}"
            );
            fixture
                .assert_native_terminal(&id, "CONVERSATION", "ERROR", true)
                .await;
            let terminal = fixture.committed_terminal(&id).await;
            assert_eq!(terminal.input().record.api_id, Some(api));
            assert_eq!(
                terminal.input().record.upstream_http_status,
                Some(status.as_u16())
            );
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].path, path(channel, api, false));
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn go_command_stream_error_eof_and_client_cancellation_never_retry_or_wait_for_usage() {
    use futures::StreamExt;
    use std::sync::Arc;
    for (channel, api) in ENTRIES {
        let (_, success) = go_command_upstream_response(api, true);
        let first = String::from_utf8(success.to_vec())
            .unwrap()
            .split("\n\n")
            .next()
            .unwrap()
            .to_owned()
            + "\n\n";
        for error_frame in [false, true] {
            let error = match api {
                ChannelApiId::Messages => {
                    "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"synthetic error\"}}\n\n"
                }
                ChannelApiId::Responses => {
                    "event: error\ndata: {\"type\":\"error\",\"code\":\"server_error\",\"message\":\"synthetic error\"}\n\n"
                }
                _ => "data: {\"error\":{\"code\":500,\"message\":\"synthetic error\"}}\n\n",
            };
            let body = if error_frame {
                format!("{first}{error}")
            } else {
                first.clone()
            };
            let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(body)).await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "go-command-stream-error.db",
                channel,
                api,
                &upstream.base_url,
            )
            .await;
            let (response, id) =
                dispatch_public_conversation(&fixture, native_protocol(api), true).await;
            let (_, body) = consume(response).await;
            fixture
                .assert_native_terminal(&id, "CONVERSATION", "ERROR", true)
                .await;
            let terminal = fixture.committed_terminal(&id).await;
            assert_eq!(terminal.input().record.api_id, Some(api));
            assert_eq!(
                upstream.requests().await.len(),
                1,
                "{channel:?}/{api:?}/{error_frame}: {body}"
            );
            upstream.stop().await;
            fixture.close().await;
        }
        let entered = Arc::new(tokio::sync::Notify::new());
        let upstream = MockUpstream::spawn_pending_stream(
            "text/event-stream",
            Bytes::from(first),
            Arc::clone(&entered),
        )
        .await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "go-command-cancel.db",
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        let (response, id) =
            dispatch_public_conversation(&fixture, native_protocol(api), true).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(3), body.next())
                .await
                .unwrap()
                .is_some()
        );
        drop(body);
        let terminal = fixture.committed_terminal(&id).await;
        assert_eq!(
            serde_json::to_value(terminal.input().record.status).unwrap(),
            "CANCELLED"
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

fn cumulative_usage_prefix(api: ChannelApiId) -> Bytes {
    let (_, source) = go_command_upstream_response(api, true);
    let source = std::str::from_utf8(&source).unwrap();
    let first = source.split("\n\n").next().unwrap();
    let mut value: Value = serde_json::from_str(
        first
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .unwrap(),
    )
    .unwrap();
    if api == ChannelApiId::Messages {
        let (prefix, _) = source.split_once("event: message_delta").unwrap();
        return Bytes::from(format!(
            "{}event: message_delta\ndata: {}\n\n",
            prefix.replace("\"output_tokens\":0", "\"output_tokens\":2"),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}})
        ));
    }
    let mut prefix = String::new();
    for output in [2, 5] {
        let usage = match api {
            ChannelApiId::ChatCompletions => json!({
                "prompt_tokens":2,"completion_tokens":output,"total_tokens":2+output,
                "prompt_tokens_details":{"cached_tokens":0},
                "completion_tokens_details":{"reasoning_tokens":0}
            }),
            ChannelApiId::Responses => json!({
                "input_tokens":2,"output_tokens":output,"total_tokens":2+output,
                "input_tokens_details":{"cached_tokens":0},
                "output_tokens_details":{"reasoning_tokens":0}
            }),
            ChannelApiId::GenerateContent => json!({
                "promptTokenCount":2,"candidatesTokenCount":output,"totalTokenCount":2+output,
                "cachedContentTokenCount":0,"thoughtsTokenCount":0,"toolUsePromptTokenCount":0
            }),
            _ => unreachable!(),
        };
        match api {
            ChannelApiId::ChatCompletions => {
                value["choices"] = json!([]);
                value["usage"] = usage;
            }
            ChannelApiId::Responses => {
                value["type"] = json!(if output == 2 {
                    "response.created"
                } else {
                    "response.in_progress"
                });
                value["sequence_number"] = json!(if output == 2 { 0 } else { 1 });
                value["response"]["usage"] = usage;
                prefix.push_str(&format!("event: {}\n", value["type"].as_str().unwrap()));
            }
            ChannelApiId::GenerateContent => value["usageMetadata"] = usage,
            _ => unreachable!(),
        }
        prefix.push_str(&format!("data: {value}\n\n"));
    }
    Bytes::from(prefix)
}

#[tokio::test]
async fn go_command_interrupted_cumulative_streams_preserve_latest_usage_in_native_facts() {
    use cyder_domain::{model::BillingScene, usage::observation::TOKEN_OUTPUT_STANDARD};
    use futures::StreamExt;
    use std::{sync::Arc, time::Duration};

    for (channel, api) in ENTRIES {
        for cancelled in [false, true] {
            let prefix = cumulative_usage_prefix(api);
            let upstream = if cancelled {
                MockUpstream::spawn_pending_stream(
                    "text/event-stream",
                    prefix,
                    Arc::new(tokio::sync::Notify::new()),
                )
                .await
            } else {
                MockUpstream::spawn_raw("text/event-stream", prefix).await
            };
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "go-command-cumulative-interrupted.db",
                channel,
                api,
                &upstream.base_url,
            )
            .await;
            fixture
                .make_scenes_metered(&[(
                    BillingScene::Conversation,
                    TOKEN_OUTPUT_STANDARD,
                    3_000_000,
                )])
                .await;
            let (response, id) =
                dispatch_public_conversation(&fixture, native_protocol(api), true).await;
            assert_eq!(response.status(), StatusCode::OK, "{channel:?}/{api:?}");
            if cancelled {
                let mut body = response.into_body().into_data_stream();
                let needle = match api {
                    ChannelApiId::ChatCompletions => "\"completion_tokens\":5",
                    ChannelApiId::GenerateContent => "\"candidatesTokenCount\":5",
                    _ => "\"output_tokens\":5",
                };
                let received = tokio::time::timeout(Duration::from_secs(3), async {
                    let mut received = Vec::new();
                    while !String::from_utf8_lossy(&received).contains(needle) {
                        let chunk = body
                            .next()
                            .await
                            .unwrap_or_else(|| {
                                panic!(
                                    "{channel:?}/{api:?}: stream ended before {needle}: {}",
                                    String::from_utf8_lossy(&received)
                                )
                            })
                            .unwrap();
                        received.extend_from_slice(&chunk);
                    }
                    received
                })
                .await
                .expect("both usage snapshots must reach the client before cancellation");
                assert!(!String::from_utf8_lossy(&received).contains("[DONE]"));
                drop(body);
            } else {
                consume(response).await;
            }
            let status = if cancelled { "CANCELLED" } else { "ERROR" };
            fixture
                .assert_native_terminal(&id, "CONVERSATION", status, true)
                .await;
            let terminal = fixture.committed_terminal(&id).await;
            let data = &terminal.input().data;
            assert!(
                data.primary_usage_flags.known(2),
                "{channel:?}/{api:?}/{status}: {data:?}"
            );
            assert!(
                data.primary_usage_flags.known(1),
                "{channel:?}/{api:?}/{status}"
            );
            assert_eq!(
                data.primary_input_tokens.get(),
                2,
                "{channel:?}/{api:?}/{status}"
            );
            assert_eq!(
                data.primary_output_tokens.get(),
                5,
                "{channel:?}/{api:?}/{status}"
            );
            assert_eq!(
                data.primary_wallet_amount_picos.get(),
                15_000_000,
                "{channel:?}/{api:?}/{status}"
            );
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

fn with_metadata(body: &[u8], stream: bool) -> Bytes {
    let add = |mut value: Value| {
        value["cost"] = json!(999);
        value["credits"] = json!(123);
        value["allowance"] = json!({"remaining":456});
        value
    };
    if !stream {
        return Bytes::from(
            serde_json::to_vec(&add(serde_json::from_slice(&body).unwrap())).unwrap(),
        );
    }
    let text = std::str::from_utf8(body)
        .unwrap()
        .lines()
        .map(|line| {
            if let Some(data) = line.strip_prefix("data: ")
                && let Ok(value) = serde_json::from_str::<Value>(data)
            {
                format!("data: {}", add(value))
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n\n";
    Bytes::from(text)
}

#[tokio::test]
async fn go_command_usage_is_rated_once_and_remote_money_metadata_never_debits_the_wallet() {
    use cyder_database::user::{UserRepository, self_credit::UserSelfCreditRepository};
    use cyder_domain::{model::BillingScene, usage::observation::TOKEN_INPUT_STANDARD};
    for (channel, api) in ENTRIES {
        let responses = [false, true]
            .into_iter()
            .map(|stream| {
                let (kind, body) = go_command_upstream_response(api, stream);
                (kind, with_metadata(&body, stream))
            })
            .collect();
        let upstream = MockUpstream::spawn_sequence(responses).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "go-command-billing.db",
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        fixture
            .make_scenes_metered(&[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 3_000_000)])
            .await;
        let before = UserRepository::get(fixture.database(), fixture.downstream_user_id())
            .await
            .unwrap()
            .wallet
            .amounts()
            .available();
        for stream in [false, true] {
            let (response, id) =
                dispatch_public_conversation(&fixture, native_protocol(api), stream).await;
            let (status, body) = consume(response).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "{channel:?}/{api:?}/{stream}: {body}"
            );
            let terminal = fixture.committed_terminal(&id).await;
            let saved = terminal.input();
            assert_eq!(
                saved.data.primary_input_tokens.get(),
                2,
                "{channel:?}/{api:?}/stream={stream}"
            );
            assert_eq!(
                saved.data.primary_output_tokens.get(),
                1,
                "{channel:?}/{api:?}/stream={stream}"
            );
            assert_eq!(saved.data.primary_wallet_amount_picos.get(), 6_000_000);
            let ledger = UserSelfCreditRepository::transactions(
                fixture.database(),
                fixture.downstream_user_id(),
                i64::MAX,
                None,
                100,
            )
            .await
            .unwrap();
            assert_eq!(
                ledger
                    .items
                    .iter()
                    .filter(|row| row.request_id.as_deref() == Some(id.as_str()))
                    .map(|row| row.amount_picos)
                    .collect::<Vec<_>>(),
                [-6_000_000]
            );
        }
        assert_eq!(
            UserRepository::get(fixture.database(), fixture.downstream_user_id())
                .await
                .unwrap()
                .wallet
                .amounts()
                .available(),
            before - 12_000_000
        );
        assert_eq!(upstream.requests().await.len(), 2);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn go_command_absent_usage_remains_unknown_in_native_facts() {
    for (channel, api) in ENTRIES {
        let (_, body) = go_command_upstream_response(api, false);
        let mut body: Value = serde_json::from_slice(&body).unwrap();
        let object = body.as_object_mut().unwrap();
        object.remove("usage");
        object.remove("usageMetadata");
        let upstream = MockUpstream::spawn(body).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "go-command-no-usage.db",
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        let (response, id) =
            dispatch_public_conversation(&fixture, native_protocol(api), false).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let terminal = fixture.committed_terminal(&id).await;
        let data = &terminal.input().data;
        assert!(!data.primary_usage_flags.known(1));
        assert!(!data.primary_usage_flags.known(2));
        assert!(
            data.billing_json
                .usage
                .iter()
                .filter(|row| row.measure == cyder_domain::usage::observation::UsageMeasure::Token)
                .all(|row| row.quantity.is_none())
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn go_command_native_tools_reasoning_and_image_input_keep_existing_wire_semantics() {
    use axum::{
        body::Body,
        http::{HeaderMap, HeaderValue, Method},
    };
    let image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=";
    for (channel, api) in ENTRIES {
        let (kind, body) = go_command_upstream_response(api, false);
        let upstream = MockUpstream::spawn_raw(kind, body).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "go-command-content.db",
            channel,
            api,
            &upstream.base_url,
        )
        .await;
        let model = fixture.requested_model();
        let (route, payload) = match api {
            ChannelApiId::ChatCompletions => (
                "/openai/v1/chat/completions".into(),
                json!({"model":model,"messages":[{"role":"user","content":[{"type":"text","text":"hi"},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{image}")}}]}],"tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object","properties":{}}}}],"reasoning_effort":"low"}),
            ),
            ChannelApiId::Responses => (
                "/openai/v1/responses".into(),
                json!({"model":model,"store":false,"input":[{"role":"user","content":[{"type":"input_text","text":"hi"},{"type":"input_image","image_url":format!("data:image/png;base64,{image}")}]}],"tools":[{"type":"function","name":"lookup","parameters":{"type":"object","properties":{}}}],"reasoning":{"effort":"low"}}),
            ),
            ChannelApiId::Messages => (
                "/anthropic/v1/messages".into(),
                json!({"model":model,"max_tokens":2048,"messages":[{"role":"user","content":[{"type":"text","text":"hi"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":image}}]}],"tools":[{"name":"lookup","input_schema":{"type":"object","properties":{}}}],"thinking":{"type":"enabled","budget_tokens":1024}}),
            ),
            ChannelApiId::GenerateContent => (
                format!("/gemini/v1beta/models/{model}:generateContent"),
                json!({"contents":[{"role":"user","parts":[{"text":"hi"},{"inlineData":{"mimeType":"image/png","data":image}}]}],"tools":[{"functionDeclarations":[{"name":"lookup","parameters":{"type":"object","properties":{}}}]}],"generationConfig":{"thinkingConfig":{"thinkingBudget":128}}}),
            ),
            _ => unreachable!(),
        };
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));
        if api == ChannelApiId::Messages {
            headers.insert(
                "x-api-key",
                HeaderValue::from_str(fixture.downstream_key()).unwrap(),
            );
            headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        } else if api == ChannelApiId::GenerateContent {
            headers.insert(
                "x-goog-api-key",
                HeaderValue::from_str(fixture.downstream_key()).unwrap(),
            );
        } else {
            headers.insert(
                "authorization",
                HeaderValue::from_str(&format!("Bearer {}", fixture.downstream_key())).unwrap(),
            );
        }
        let (response, id) = fixture
            .request(
                Method::POST,
                &route,
                headers,
                Body::from(serde_json::to_vec(&payload).unwrap()),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{channel:?}/{api:?}: {body}");
        fixture
            .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
            .await;
        let saved = fixture.committed_terminal(&id).await;
        assert_eq!(saved.input().record.api_id, Some(api));
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert!(serde_json::to_string(&wire).unwrap().contains("lookup"));
        assert!(serde_json::to_string(&wire).unwrap().contains(image));
        match api {
            ChannelApiId::ChatCompletions => assert_eq!(wire["reasoning_effort"], "low"),
            ChannelApiId::Responses => assert_eq!(wire["reasoning"]["effort"], "low"),
            ChannelApiId::Messages => assert_eq!(wire["thinking"]["budget_tokens"], 1024),
            ChannelApiId::GenerateContent => assert_eq!(
                wire["generationConfig"]["thinkingConfig"]["thinkingBudget"],
                128
            ),
            _ => unreachable!(),
        }
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn go_command_gateway_stateless_history_refusal_and_opaque_business_json_are_preserved() {
    for channel in [ChannelType::OpencodeGo, ChannelType::CommandCode] {
        for api in [ChannelApiId::Responses, ChannelApiId::ChatCompletions] {
            let (kind, body) = go_command_upstream_response(api, false);
            let upstream = MockUpstream::spawn_raw(kind, body).await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                "go-command-opaque.db",
                channel,
                api,
                &upstream.base_url,
            )
            .await;
            let (response,id)=fixture.post_json("/openai/v1/responses",json!({"model":fixture.requested_model(),"input":"hi","previous_response_id":"resp_opaque_history"})).await;
            let (status, body) = consume(response).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(upstream.requests().await.is_empty());
            fixture
                .assert_native_terminal(&id, "CONVERSATION", "ERROR", false)
                .await;
            let (response,id)=fixture.post_json("/openai/v1/responses",json!({"model":fixture.requested_model(),"input":"hi","tools":[{"type":"function","name":"lookup","parameters":{"type":"object","properties":{"previous_response_id":{"const":"opaque-business-data"}}}}]})).await;
            let (status, body) = consume(response).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1);
            assert!(
                std::str::from_utf8(&requests[0].body)
                    .unwrap()
                    .contains("opaque-business-data")
            );
            fixture
                .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
                .await;
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn go_command_undeclared_images_and_utilities_remain_zero_dispatch_refusals() {
    for channel in [ChannelType::OpencodeGo, ChannelType::CommandCode] {
        let upstream =
            MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            "go-command-operation-refusal.db",
            channel,
            &upstream.base_url,
        )
        .await;
        for (route, payload, operation) in [
            (
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model(),"prompt":"image"}),
                "IMAGE_GENERATION",
            ),
            (
                "/openai/v1/embeddings",
                json!({"model":fixture.requested_model(),"input":"embedding"}),
                "EMBEDDING",
            ),
            (
                "/openai/v1/rerank",
                json!({"model":fixture.requested_model(),"query":"query","documents":["doc"]}),
                "RERANK",
            ),
        ] {
            let (response, id) = fixture.post_json(route, payload).await;
            let (status, body) = consume(response).await;
            assert!(!status.is_success(), "{channel:?}/{operation}: {body}");
            fixture
                .assert_native_terminal(&id, operation, "ERROR", false)
                .await;
        }
        assert!(upstream.requests().await.is_empty());
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn go_command_all_56_text_cells_pin_the_actual_entry_and_keep_native_usage() {
    let mut cells = 0;
    for (channel, api) in ENTRIES {
        for stream in [false, true] {
            let (content_type, body) = go_command_upstream_response(api, stream);
            let upstream = MockUpstream::spawn_raw(content_type, body).await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                &format!("go-command-{channel:?}-{api:?}-{stream}.db"),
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
                        c.options.fixed_session_id = Some("fixed-a".into());
                    })
                    .await;
            }
            for (index, protocol) in PROTOCOLS.into_iter().enumerate() {
                let (response, id) = dispatch_public_conversation(&fixture, protocol, stream).await;
                let (status, body) = consume(response).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{channel:?}/{api:?}/{protocol:?}/{stream}: {body}"
                );
                assert_text_and_terminal(protocol, stream, &body);
                fixture
                    .assert_native_terminal(&id, "CONVERSATION", "SUCCESS", true)
                    .await;
                let terminal = fixture.committed_terminal(&id).await;
                let saved = terminal.input();
                assert_eq!(saved.record.api_id, Some(api));
                assert_eq!(
                    saved.record.provider_id.unwrap().get(),
                    fixture.provider_id()
                );
                assert_eq!(
                    saved.record.model_id.unwrap().get(),
                    fixture.physical_model_id()
                );
                assert_eq!(
                    saved.data.primary_input_tokens.get(),
                    2,
                    "{channel:?}/{api:?}/stream={stream}"
                );
                assert_eq!(
                    saved.data.primary_output_tokens.get(),
                    1,
                    "{channel:?}/{api:?}/stream={stream}"
                );
                assert_eq!(
                    saved.data.primary_token_lower_bound.get(),
                    3,
                    "{channel:?}/{api:?}/stream={stream}"
                );
                let requests = upstream.requests().await;
                assert_eq!(
                    requests.len(),
                    index + 1,
                    "{channel:?}/{api:?}/{protocol:?}/{stream}"
                );
                let request = requests.last().unwrap();
                assert_eq!(request.method, axum::http::Method::POST);
                assert_eq!(request.path, path(channel, api, stream));
                assert_eq!(
                    request.query.as_deref(),
                    (api == ChannelApiId::GenerateContent && stream).then_some("alt=sse")
                );
                assert_eq!(
                    request.headers.get("authorization").unwrap(),
                    "Bearer image-provider-secret"
                );
                assert!(!request.headers.contains_key("x-api-key"));
                assert!(!request.headers.contains_key("x-goog-api-key"));
                assert_eq!(
                    request.headers.contains_key("anthropic-version"),
                    api == ChannelApiId::Messages
                );
                if channel == ChannelType::OpencodeGo {
                    assert_eq!(
                        request.headers.get_all("x-opencode-session").iter().count(),
                        1
                    );
                    assert_eq!(
                        request.headers.get("x-opencode-session").unwrap(),
                        "fixed-a"
                    );
                } else {
                    assert!(!request.headers.contains_key("x-opencode-session"));
                }
                let wire: Value = serde_json::from_slice(&request.body).unwrap();
                if api != ChannelApiId::GenerateContent {
                    assert_eq!(wire["model"], "upstream-image-model");
                    assert_eq!(wire["stream"], stream);
                }
                cells += 1;
            }
            upstream.stop().await;
            fixture.close().await;
        }
    }
    assert_eq!(cells, 56);
}

#[tokio::test]
async fn go_command_normal_policy_prefers_same_wire_then_default_without_model_endpoint_rules() {
    for (channel, disabled, protocol, expected) in [
        (
            ChannelType::OpencodeGo,
            false,
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
        ),
        (
            ChannelType::CommandCode,
            false,
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
        ),
        (
            ChannelType::CommandCode,
            true,
            DownstreamProtocol::Anthropic,
            ChannelApiId::ChatCompletions,
        ),
        (
            ChannelType::CommandCode,
            false,
            DownstreamProtocol::Gemini,
            ChannelApiId::ChatCompletions,
        ),
    ] {
        let (content_type, body) = go_command_upstream_response(expected, false);
        let upstream = MockUpstream::spawn_raw(content_type, body).await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            "go-command-policy.db",
            channel,
            &upstream.base_url,
        )
        .await;
        if disabled {
            fixture
                .update_channel_config(|c| {
                    let ChannelConfig::CommandCode(c) = c else {
                        unreachable!()
                    };
                    c.generation_api_policy = GenerationApiPolicy::try_new(
                        channel,
                        ChannelApiId::ChatCompletions,
                        [ChannelApiId::Messages],
                    )
                    .unwrap();
                })
                .await;
        }
        let (response, id) = dispatch_public_conversation(&fixture, protocol, false).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            fixture.committed_terminal(&id).await.input().record.api_id,
            Some(expected)
        );
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, path(channel, expected, false));
        upstream.stop().await;
        fixture.close().await;
    }
}
