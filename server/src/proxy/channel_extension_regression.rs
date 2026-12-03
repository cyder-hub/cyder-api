//! Full Router regression for the channel extensions.
//!
//! These tests deliberately enter through the four public protocol surfaces,
//! use the current authentication/catalog path, dispatch to a loopback mock,
//! and then read the persisted graph. They do not call transform helpers
//! directly and they never contact a real provider.

use axum::{body::Bytes, http::StatusCode};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelType},
    enums::DownstreamProtocol,
    model::{CapabilityModelDraft, ModelCapability, ModelCapabilitySet},
};
use serde_json::{Value, json};

use super::direct_execution_regression::images::{ImageRouterFixture, MockUpstream, consume};

mod go_command;
mod ollama_cloud;

#[tokio::test]
async fn deepseek_chat_dispatches_pi_ai_store_false_and_native_extensions() {
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(CHAT_SSE)).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "deepseek-chat-native-extensions.sqlite",
        ChannelType::Deepseek,
        &upstream.base_url,
    )
    .await;
    let mut request = json!({
        "model": fixture.requested_model(),
        "messages": [{"role": "user", "content": "hi"}],
        "stream": true,
        "store": false,
        "vendor_extension": {"opaque": true},
    });
    let path = "/openai/v1/chat/completions";
    let (response, request_id) = fixture.post_json(path, request.clone()).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stream = body["raw"].as_str().unwrap();
    assert!(stream.contains("data: [DONE]"), "{stream}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/chat/completions");
    let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["store"], false);
    assert_eq!(sent["vendor_extension"], request["vendor_extension"]);
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;

    request["store"] = json!("false");
    let (response, request_id) = fixture.post_json(path, request).await;
    assert_eq!(consume(response).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "ERROR", false)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn deepseek_chat_replays_tool_calls_marked_as_empty_thinking() {
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "deepseek-chat-segmented-thinking.sqlite",
        ChannelType::Deepseek,
        &upstream.base_url,
    )
    .await;
    let request = json!({
        "model": fixture.requested_model(),
        "thinking": {"type": "enabled"},
        "tools": [{"type": "function", "function": {"name": "lookup", "parameters": {"type": "object"}}}],
        "messages": [
            {"role": "user", "content": "Compare two results"},
            {"role": "assistant", "content": null, "reasoning_content": "Get the first result",
                "tool_calls": [{"type": "function", "id": "call-one", "function": {"name": "lookup", "arguments": "{}"}}]},
            {"role": "tool", "tool_call_id": "call-one", "content": "First result"},
            {"role": "assistant", "content": null, "reasoning_content": "Get the second result",
                "tool_calls": [{"type": "function", "id": "call-two", "function": {"name": "lookup", "arguments": "{}"}}]},
            {"role": "tool", "tool_call_id": "call-two", "content": "Second result"},
            {"role": "assistant", "content": "The results agree."},
            {"role": "user", "content": "What does that imply?"},
            {"role": "assistant", "content": null, "tool_calls": [
                {"type": "function", "id": "call_00_ET_abcdefghijklmnopqrst0369", "function": {"name": "lookup", "arguments": "{}"}},
                {"type": "function", "id": "call_01_ET_uvwxyzABCDEFGHIJKLMN1750", "function": {"name": "lookup", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "call_00_ET_abcdefghijklmnopqrst0369", "content": "First result detail"},
            {"role": "tool", "tool_call_id": "call_01_ET_uvwxyzABCDEFGHIJKLMN1750", "content": "Second result detail"}
        ]
    });
    let (response, request_id) = fixture
        .post_json("/openai/v1/chat/completions", request.clone())
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["messages"], request["messages"]);
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn chat_reasoning_delivery_sets_persisted_ttft_before_the_answer() {
    use axum::body::Body;
    use futures::StreamExt;
    use std::{convert::Infallible, sync::Arc, time::Duration};
    use tokio::sync::{Notify, oneshot};

    let release_answer = Arc::new(Notify::new());
    let app = axum::Router::new().fallback({
        let gate = release_answer.clone();
        move || {
            let gate = gate.clone();
            async move {
                let frames = async_stream::stream! {
                    yield Ok::<_, Infallible>(Bytes::from_static(br#"data: {"id":"gen-timing","object":"chat.completion.chunk","created":1,"model":"upstream-image-model","choices":[{"index":0,"delta":{"reasoning":"thinking","reasoning_details":[{"type":"reasoning.text","text":"thinking","format":"unknown","index":0}]},"finish_reason":null}]}

data: {"id":"gen-timing","object":"chat.completion.chunk","created":1,"model":"upstream-image-model","choices":[{"index":0,"delta":{},"finish_reason":null}]}

"#));
                    gate.notified().await;
                    // Hold the answer upstream while the client keeps consuming the stream.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    yield Ok(Bytes::from_static(br#"data: {"id":"gen-timing","object":"chat.completion.chunk","created":1,"model":"upstream-image-model","choices":[{"index":0,"delta":{"content":"answer"},"finish_reason":null}]}

data: {"id":"gen-timing","object":"chat.completion.chunk","created":1,"model":"upstream-image-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":4,"total_tokens":6}}

data: [DONE]

"#));
                };
                ([("content-type","text/event-stream")], Body::from_stream(frames))
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel();
    let upstream = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    for channel in [ChannelType::Openrouter, ChannelType::CommandCode] {
        let fixture = ImageRouterFixture::new_for_conversation_api(
            "chat-reasoning-ttft.db",
            channel,
            ChannelApiId::ChatCompletions,
            &base,
        )
        .await;
        let (response, id) =
            dispatch_public_conversation(&fixture, DownstreamProtocol::Openai, true).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(5), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(
            std::str::from_utf8(&first)
                .unwrap()
                .contains("reasoning_details")
        );
        // Consuming the empty delta proves the worker already received the reasoning frame's ACK.
        let empty = tokio::time::timeout(Duration::from_secs(5), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(
            std::str::from_utf8(&empty)
                .unwrap()
                .contains("\"delta\":{}")
        );
        release_answer.notify_one();
        let tail = axum::body::to_bytes(Body::from_stream(body), 64 * 1024)
            .await
            .unwrap();
        assert!(std::str::from_utf8(&tail).unwrap().contains("answer"));
        let completed = fixture.committed_terminal(&id).await;
        let record = completed.input();
        let first_token = record.data.first_token_after_ms.unwrap();
        assert!(first_token >= record.data.first_response_body_after_ms.unwrap());
        assert!(
            record.record.total_duration_ms - first_token >= 80,
            "{channel:?}: first token should precede the delayed answer"
        );
        assert_eq!(record.data.primary_output_tokens.get(), 4);
        fixture.close().await;
    }
    stop.send(()).unwrap();
    upstream.await.unwrap();
}

const CHAT_JSON: &[u8] = br#"{
  "id":"chatcmpl-matrix","object":"chat.completion","created":1,
  "model":"upstream-image-model",
  "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
  "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
}"#;

const CHAT_ERROR_JSON: &[u8] = br#"{"error":{"code":429,"message":"rate limit exceeded"}}"#;

const CHAT_SSE: &[u8] = br#"data: {"id":"chatcmpl-matrix","object":"chat.completion.chunk","created":1,"model":"upstream-image-model","choices":[{"index":0,"delta":{"role":"assistant","content":"ok"},"finish_reason":null}]}

data: {"id":"chatcmpl-matrix","object":"chat.completion.chunk","created":1,"model":"upstream-image-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}}

data: [DONE]

"#;

const RESPONSES_JSON: &[u8] = br#"{
  "id":"resp-matrix","object":"response","created_at":1,"completed_at":1,
  "status":"completed","incomplete_details":null,"model":"upstream-image-model",
  "output":[{"id":"msg-matrix","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"ok","annotations":[]}]}],
  "error":null,"store":false,"background":false,
  "usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}
}"#;

const RESPONSES_SSE: &[u8] = br#"event: response.created
data: {"type":"response.created","sequence_number":0,"response":{"id":"resp-matrix","object":"response","created_at":1,"completed_at":null,"status":"in_progress","incomplete_details":null,"model":"upstream-image-model","output":[],"error":null,"store":false,"background":false}}

event: response.output_item.added
data: {"type":"response.output_item.added","sequence_number":1,"output_index":0,"item":{"id":"msg-matrix","type":"message","status":"in_progress","role":"assistant","content":[]}}

event: response.output_text.delta
data: {"type":"response.output_text.delta","sequence_number":2,"item_id":"msg-matrix","output_index":0,"content_index":0,"delta":"ok","logprobs":[]}

event: response.output_item.done
data: {"type":"response.output_item.done","sequence_number":3,"output_index":0,"item":{"id":"msg-matrix","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"ok","annotations":[]}]}}

event: response.completed
data: {"type":"response.completed","sequence_number":4,"response":{"id":"resp-matrix","object":"response","created_at":1,"completed_at":1,"status":"completed","incomplete_details":null,"model":"upstream-image-model","output":[{"id":"msg-matrix","type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"ok","annotations":[]}]}],"error":null,"store":false,"background":false,"usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}}}

"#;

const MESSAGES_JSON: &[u8] = br#"{
  "id":"msg-matrix","type":"message","role":"assistant","model":"upstream-image-model",
  "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","stop_sequence":null,
  "usage":{"input_tokens":2,"output_tokens":1}
}"#;

const MESSAGES_SSE: &[u8] = br#"event: message_start
data: {"type":"message_start","message":{"id":"msg-matrix","type":"message","role":"assistant","model":"upstream-image-model","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":2,"output_tokens":0}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"input_tokens":2,"output_tokens":1}}

event: message_stop
data: {"type":"message_stop"}

"#;

const GEMINI_JSON: &[u8] = br#"{
  "candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":"ok"}]}}],
  "usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1,"totalTokenCount":3}
}"#;

const GEMINI_SSE: &[u8] = br#"data: {"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"ok"}]}}]}

data: {"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":""}]}}],"usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1,"totalTokenCount":3}}

"#;

pub(super) fn upstream_response(
    api_id: ChannelApiId,
    stream: bool,
) -> (&'static str, &'static [u8]) {
    match (api_id, stream) {
        (ChannelApiId::ChatCompletions, false) => ("application/json", CHAT_JSON),
        (ChannelApiId::ChatCompletions, true) => ("text/event-stream", CHAT_SSE),
        (ChannelApiId::Responses, false) => ("application/json", RESPONSES_JSON),
        (ChannelApiId::Responses, true) => ("text/event-stream", RESPONSES_SSE),
        (ChannelApiId::Messages, false) => ("application/json", MESSAGES_JSON),
        (ChannelApiId::Messages, true) => ("text/event-stream", MESSAGES_SSE),
        (ChannelApiId::GenerateContent, false) => ("application/json", GEMINI_JSON),
        (ChannelApiId::GenerateContent, true) => ("text/event-stream", GEMINI_SSE),
        _ => unreachable!("conversation matrix only contains generation APIs"),
    }
}

pub(super) fn go_command_upstream_response(
    api_id: ChannelApiId,
    stream: bool,
) -> (&'static str, Bytes) {
    fn complete_usage(value: &mut Value, api: ChannelApiId) {
        let usage = if api == ChannelApiId::GenerateContent {
            value.get_mut("usageMetadata")
        } else if value.get("type").and_then(Value::as_str) == Some("message_start") {
            value.get_mut("message").and_then(|m| m.get_mut("usage"))
        } else if value.get("type").and_then(Value::as_str) == Some("response.completed") {
            value.get_mut("response").and_then(|r| r.get_mut("usage"))
        } else {
            value.get_mut("usage")
        };
        if let Some(usage) = usage {
            match api {
                ChannelApiId::ChatCompletions => {
                    usage["prompt_tokens_details"] = json!({"cached_tokens":0});
                    usage["completion_tokens_details"] = json!({"reasoning_tokens":0});
                }
                ChannelApiId::Responses => {
                    usage["input_tokens_details"] = json!({"cached_tokens":0});
                    usage["output_tokens_details"] = json!({"reasoning_tokens":0});
                }
                ChannelApiId::Messages => {
                    usage["cache_read_input_tokens"] = json!(0);
                    usage["cache_creation_input_tokens"] = json!(0);
                }
                ChannelApiId::GenerateContent => {
                    usage["cachedContentTokenCount"] = json!(0);
                    usage["thoughtsTokenCount"] = json!(0);
                    usage["toolUsePromptTokenCount"] = json!(0);
                }
                _ => unreachable!(),
            }
        }
    }
    // Synthetic plain text explicitly reports zero cache/reasoning/tool usage.
    let (kind, body) = upstream_response(api_id, stream);
    if !stream {
        let mut value: Value = serde_json::from_slice(body).unwrap();
        complete_usage(&mut value, api_id);
        return (kind, Bytes::from(serde_json::to_vec(&value).unwrap()));
    }
    let text = std::str::from_utf8(body)
        .unwrap()
        .lines()
        .map(|line| {
            if let Some(data) = line.strip_prefix("data: ")
                && let Ok(mut value) = serde_json::from_str::<Value>(data)
            {
                complete_usage(&mut value, api_id);
                format!("data: {value}")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n\n";
    (kind, Bytes::from(text))
}

fn expected_upstream_path(api_id: ChannelApiId, stream: bool) -> &'static str {
    match (api_id, stream) {
        (ChannelApiId::ChatCompletions, _) => "/v1/chat/completions",
        (ChannelApiId::Responses, _) => "/v1/responses",
        (ChannelApiId::Messages, _) => "/v1/messages",
        (ChannelApiId::GenerateContent, false) => {
            "/v1beta/models/upstream-image-model:generateContent"
        }
        (ChannelApiId::GenerateContent, true) => {
            "/v1beta/models/upstream-image-model:streamGenerateContent"
        }
        _ => unreachable!("conversation matrix only contains generation APIs"),
    }
}

/// OpenRouter keeps one `/api/v1` root and appends the platform path.
fn expected_openrouter_path(api_id: ChannelApiId) -> &'static str {
    match api_id {
        ChannelApiId::ChatCompletions => "/api/v1/chat/completions",
        ChannelApiId::Responses => "/api/v1/responses",
        ChannelApiId::Messages => "/api/v1/messages",
        _ => unreachable!("OpenRouter conversation matrix only contains three APIs"),
    }
}

/// OpenCode Zen keeps one `/v1` root and reuses the shared protocol paths.
fn expected_zen_path(api_id: ChannelApiId, stream: bool) -> &'static str {
    match (api_id, stream) {
        (ChannelApiId::ChatCompletions, _) => "/v1/chat/completions",
        (ChannelApiId::Responses, _) => "/v1/responses",
        (ChannelApiId::Messages, _) => "/v1/messages",
        (ChannelApiId::GenerateContent, false) => "/v1/models/upstream-image-model:generateContent",
        (ChannelApiId::GenerateContent, true) => {
            "/v1/models/upstream-image-model:streamGenerateContent"
        }
        _ => unreachable!("Zen conversation matrix only contains four APIs"),
    }
}

/// The credential carrier is per entry: Chat/Responses use Bearer, Messages
/// uses `x-api-key` and GenerateContent uses `x-goog-api-key`.
fn expected_auth(channel: ChannelType, api_id: ChannelApiId) -> (&'static str, &'static str) {
    match (channel, api_id) {
        (ChannelType::OpencodeZen, ChannelApiId::Messages) => {
            ("x-api-key", "image-provider-secret")
        }
        (ChannelType::OpencodeZen, ChannelApiId::GenerateContent) => {
            ("x-goog-api-key", "image-provider-secret")
        }
        _ => ("authorization", "Bearer image-provider-secret"),
    }
}

async fn dispatch_public_conversation(
    fixture: &ImageRouterFixture,
    protocol: DownstreamProtocol,
    stream: bool,
) -> (axum::response::Response, String) {
    let model = fixture.requested_model();
    match protocol {
        DownstreamProtocol::Openai => {
            fixture
                .post_json(
                    "/openai/v1/chat/completions",
                    json!({
                        "model": model,
                        "messages": [{"role":"user","content":"hi"}],
                        "stream": stream
                    }),
                )
                .await
        }
        DownstreamProtocol::Responses => {
            fixture
                .post_json(
                    "/openai/v1/responses",
                    json!({"model":model,"input":"hi","stream":stream,"store":false}),
                )
                .await
        }
        DownstreamProtocol::Anthropic => {
            fixture
                .post_json(
                    "/anthropic/v1/messages",
                    json!({
                        "model":model,
                        "max_tokens":8,
                        "messages":[{"role":"user","content":"hi"}],
                        "stream":stream
                    }),
                )
                .await
        }
        DownstreamProtocol::Gemini => {
            let action = if stream {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            fixture
                .post_gemini_json(
                    &format!("/gemini/v1beta/models/{model}:{action}"),
                    json!({"contents":[{"role":"user","parts":[{"text":"hi"}]}]}),
                )
                .await
        }
    }
}

#[tokio::test]
async fn all_104_declared_channel_conversation_cells_cross_the_real_router_once() {
    let targets = [
        (ChannelType::Cliproxyapi, ChannelApiId::ChatCompletions),
        (ChannelType::Cliproxyapi, ChannelApiId::Responses),
        (ChannelType::Cliproxyapi, ChannelApiId::Messages),
        (ChannelType::Cliproxyapi, ChannelApiId::GenerateContent),
        (ChannelType::Siliconflow, ChannelApiId::ChatCompletions),
        (ChannelType::Siliconflow, ChannelApiId::Messages),
        (ChannelType::Openrouter, ChannelApiId::ChatCompletions),
        (ChannelType::Openrouter, ChannelApiId::Responses),
        (ChannelType::Openrouter, ChannelApiId::Messages),
        (ChannelType::OpencodeZen, ChannelApiId::ChatCompletions),
        (ChannelType::OpencodeZen, ChannelApiId::Responses),
        (ChannelType::OpencodeZen, ChannelApiId::Messages),
        (ChannelType::OpencodeZen, ChannelApiId::GenerateContent),
    ];
    let protocols = [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ];
    let mut cells = 0usize;

    for (channel, api_id) in targets {
        for stream in [false, true] {
            let (content_type, body) = upstream_response(api_id, stream);
            let upstream = MockUpstream::spawn_raw(content_type, Bytes::from_static(body)).await;
            let fixture = ImageRouterFixture::new_for_conversation_api(
                &format!("matrix-{channel:?}-{api_id:?}-{stream}.sqlite"),
                channel,
                api_id,
                &upstream.base_url,
            )
            .await;

            for protocol in protocols {
                let (response, request_id) =
                    dispatch_public_conversation(&fixture, protocol, stream).await;
                let (status, body) = consume(response).await;
                let diagnostics = if status == StatusCode::OK {
                    Vec::new()
                } else {
                    fixture.request_diagnostics(&request_id).await
                };
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{channel:?}/{api_id:?}/{protocol:?}/stream={stream}: {body}; diagnostics={diagnostics:?}"
                );
                let summary = fixture.request_summary(&request_id).await;
                assert_eq!(
                    summary.record.status, "SUCCESS",
                    "persisted status for {channel:?}/{api_id:?}/{protocol:?}/stream={stream}: {summary:?}"
                );
                fixture
                    .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
                    .await;
                cells += 1;
            }

            let requests = upstream.requests().await;
            assert_eq!(requests.len(), protocols.len());
            for request in requests {
                assert_eq!(request.method, axum::http::Method::POST);
                let wire: Value = serde_json::from_slice(&request.body).unwrap();
                match channel {
                    ChannelType::Openrouter => {
                        assert_eq!(request.path, expected_openrouter_path(api_id));
                        assert_eq!(request.query, None);
                        // The administrator policy is materialized on the real
                        // upstream body for all three conversation APIs.
                        assert_eq!(wire["provider"]["require_parameters"], true);
                    }
                    ChannelType::OpencodeZen => {
                        assert_eq!(request.path, expected_zen_path(api_id, stream));
                        if api_id == ChannelApiId::GenerateContent {
                            assert_eq!(request.query.as_deref(), stream.then_some("alt=sse"));
                        } else {
                            assert_eq!(request.query, None);
                        }
                    }
                    _ => {
                        assert_eq!(request.path, expected_upstream_path(api_id, stream));
                        if api_id == ChannelApiId::GenerateContent {
                            assert_eq!(request.query.as_deref(), stream.then_some("alt=sse"));
                        } else {
                            assert_eq!(request.query, None);
                        }
                    }
                }
                // Exactly the selected entry's credential carrier is installed.
                let (auth_header, auth_value) = expected_auth(channel, api_id);
                assert_eq!(
                    request
                        .headers
                        .get(auth_header)
                        .and_then(|value| value.to_str().ok()),
                    Some(auth_value),
                    "{channel:?}/{api_id:?}"
                );
                for absent in ["authorization", "x-goog-api-key", "x-api-key"] {
                    assert_eq!(
                        request.headers.contains_key(absent),
                        absent == auth_header,
                        "{channel:?}/{api_id:?}/{absent}"
                    );
                }
                assert_eq!(
                    request.headers.contains_key("anthropic-version"),
                    matches!(
                        (channel, api_id),
                        (ChannelType::OpencodeZen, ChannelApiId::Messages)
                    ),
                    "{channel:?}/{api_id:?}"
                );
                if api_id != ChannelApiId::GenerateContent {
                    assert_eq!(wire["model"], "upstream-image-model");
                    assert_eq!(wire["stream"], stream);
                }
            }
            upstream.stop().await;
            fixture.close().await;
        }
    }
    assert_eq!(cells, 104);
}

#[tokio::test]
async fn openrouter_policy_and_hosted_controls_are_refused_with_zero_upstream_calls() {
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "openrouter-policy-refusal.sqlite",
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model().to_owned();
    for body in [
        json!({
            "model": model,
            "messages": [{"role":"user","content":"hi"}],
            "provider": {"require_parameters": false}
        }),
        json!({
            "model": model,
            "messages": [{"role":"user","content":"hi"}],
            "models": ["example-vendor/other-model"]
        }),
        json!({
            "model": model,
            "messages": [{"role":"user","content":"hi"}],
            "plugins": [{"id":"web"}]
        }),
        json!({
            "model": model,
            "messages": [{"role":"user","content":"hi"}],
            "tools": [{"type":"openrouter:image_generation"}]
        }),
    ] {
        let (response, request_id) = fixture
            .post_json("/openai/v1/chat/completions", body.clone())
            .await;
        let (status, _) = consume(response).await;
        assert_ne!(status, StatusCode::OK, "{body}");
        // The refused request is recorded without any upstream call.
        fixture
            .assert_native_terminal(&request_id, "CONVERSATION", "ERROR", false)
            .await;
    }
    assert!(
        upstream.requests().await.is_empty(),
        "a refused control must never reach the upstream"
    );
    upstream.stop().await;
    fixture.close().await;

    // The same surface succeeds while the gateway applies the administrator
    // policy on top of a legal caller routing preference.
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "openrouter-policy-accept.sqlite",
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({
                "model": model,
                "messages": [{"role":"user","content":"hi"}],
                "provider": {"only": ["example-provider"]}
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["provider"]["only"], json!(["example-provider"]));
    assert_eq!(wire["provider"]["require_parameters"], true);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn patched_default_failure_is_persisted_without_api_reselection_or_retry() {
    let upstream = MockUpstream::spawn_raw_status(
        StatusCode::INTERNAL_SERVER_ERROR,
        "application/json",
        Bytes::from_static(br#"{"error":{"message":"synthetic upstream failure"}}"#),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "cli-patch-no-reselection.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
    )
    .await;
    fixture
        .add_provider_header_patch(
            ApiRequestContractId::ChatCompletions,
            "x-cyder-matrix-patch",
            "applied",
        )
        .await;
    let (response, request_id) =
        dispatch_public_conversation(&fixture, DownstreamProtocol::Openai, false).await;
    let (status, _) = consume(response).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(requests[0].headers["x-cyder-matrix-patch"], "applied");
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "ERROR", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires the dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database; run sequentially"]
async fn postgres_channel_router_persists_one_native_graph() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL 17 database");
    let _owned_postgres = cyder_database::test_support::fresh::OwnedPostgres::new();
    assert_eq!(_owned_postgres.url(), &database_url);
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let database = cyder_database::TestDatabase::new_postgres(&database_url).await;
    let fixture = ImageRouterFixture::new_with_database_for_conversation_api(
        database,
        ChannelType::Siliconflow,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (response, request_id) =
        dispatch_public_conversation(&fixture, DownstreamProtocol::Responses, false).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn zen_single_entry_instances_never_dispatch_a_disabled_entry() {
    // An administrator splits a Zen instance per entry and enables only the API
    // that entry serves. Every request that succeeds must cross the enabled
    // entry's own path; a request that cannot be served must be refused with
    // zero upstream calls. A disabled entry is never selected or dispatched.
    let protocols = [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ];
    let mut served = 0usize;
    let mut refused = 0usize;
    for enabled in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
        ChannelApiId::GenerateContent,
    ] {
        for stream in [false, true] {
            for protocol in protocols {
                // One isolated instance per cell keeps every cell's evidence
                // graph independent, matching the other Router regressions.
                let (content_type, body) = upstream_response(enabled, stream);
                let upstream =
                    MockUpstream::spawn_raw(content_type, Bytes::from_static(body)).await;
                let fixture = ImageRouterFixture::new_for_conversation_api(
                    &format!("zen-single-{enabled:?}-{protocol:?}-{stream}.sqlite"),
                    ChannelType::OpencodeZen,
                    enabled,
                    &upstream.base_url,
                )
                .await;

                let (response, request_id) =
                    dispatch_public_conversation(&fixture, protocol, stream).await;
                let (status, body) = consume(response).await;
                let requests = upstream.requests().await;
                if status == StatusCode::OK {
                    assert_eq!(
                        requests.len(),
                        1,
                        "{enabled:?}/{protocol:?}/{stream}: {body}"
                    );
                    assert_eq!(
                        requests[0].path,
                        expected_zen_path(enabled, stream),
                        "{enabled:?}/{protocol:?}/stream={stream} must use the enabled entry"
                    );
                    fixture
                        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
                        .await;
                    served += 1;
                } else {
                    assert!(
                        requests.is_empty(),
                        "{enabled:?}/{protocol:?}/stream={stream} was refused and must not dispatch"
                    );
                    refused += 1;
                }
                upstream.stop().await;
                fixture.close().await;
            }
        }
    }
    // Zen serves every downstream protocol through its four entries, and all
    // four entries are reachable from at least one downstream.
    assert_eq!(served, 4 * 2 * 4);
    assert_eq!(refused, 0);
}

#[tokio::test]
async fn zen_upstream_entry_error_is_reported_once_without_reselection() {
    // A model/entry mismatch is the upstream's answer. Cyder reports the single
    // real failure, keeps the executed fact and never tries another entry.
    let upstream = MockUpstream::spawn_raw_status(
        StatusCode::BAD_REQUEST,
        "application/json",
        Bytes::from_static(br#"{"error":{"message":"model not available on this entry","type":"invalid_request_error"}}"#),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "zen-entry-error.sqlite",
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (response, request_id) =
        dispatch_public_conversation(&fixture, DownstreamProtocol::Openai, false).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "ERROR", true)
        .await;
    assert_eq!(
        upstream.requests().await.len(),
        1,
        "a Zen entry error is reported once and never re-dispatched"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn http_200_error_envelopes_persist_as_application_failures() {
    for (index, channel) in [ChannelType::Openrouter, ChannelType::OpencodeZen]
        .into_iter()
        .enumerate()
    {
        let upstream =
            MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_ERROR_JSON)).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("http-200-error-{index}.sqlite"),
            channel,
            ChannelApiId::ChatCompletions,
            &upstream.base_url,
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/chat/completions",
                json!({
                    "model": fixture.requested_model(),
                    "messages": [{"role": "user", "content": "hello"}]
                }),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["error"]["code"], 429);
        assert_eq!(upstream.requests().await.len(), 1);
        fixture
            .assert_native_terminal(&request_id, "CONVERSATION", "ERROR", true)
            .await;
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn zen_undeclared_operations_are_refused_with_zero_upstream_calls() {
    // Zen declares four conversation entries and nothing else: no Images,
    // Embedding, Rerank or CountTokens. Those operations must fail locally so
    // the upstream call count stays exactly zero.
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "zen-undeclared-operations.sqlite",
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model().to_owned();
    for (path, body) in [
        (
            "/openai/v1/embeddings",
            json!({"model": model, "input": "hi"}),
        ),
        (
            "/openai/v1/rerank",
            json!({"model": model, "query": "q", "documents": ["a"]}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "a synthetic pattern"}),
        ),
    ] {
        let (response, _) = fixture.post_json(path, body).await;
        let (status, _) = consume(response).await;
        assert_ne!(status, StatusCode::OK, "{path} must not be served by Zen");
    }
    let (response, _) = fixture
        .post_gemini_json(
            &format!("/gemini/v1beta/models/{model}:countTokens"),
            json!({"contents":[{"role":"user","parts":[{"text":"hi"}]}]}),
        )
        .await;
    let (status, _) = consume(response).await;
    assert_ne!(status, StatusCode::OK, "Zen declares no CountTokens entry");
    assert!(
        upstream.requests().await.is_empty(),
        "an undeclared operation must never reach the upstream"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn zen_cost_frames_never_become_output_usage_or_failure() {
    // The oa-compat cost frame is platform metadata: the downstream response
    // must contain exactly the model text, the persisted request must be a
    // success with the real token usage, and the frame must not add a
    // completion or an error.
    let sse = concat!(
        "data: {\"id\":\"zen-meta\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"zen-meta\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"zen-meta\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":1,\"total_tokens\":3}}\n\n",
        "data: {\"choices\":[],\"cost\":\"0.000123\"}\n\n",
        "data: [DONE]\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "zen-cost-frame.sqlite",
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (response, request_id) =
        dispatch_public_conversation(&fixture, DownstreamProtocol::Openai, true).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let downstream = body.to_string();
    assert!(downstream.contains("ok"), "{downstream}");
    assert!(
        !downstream.contains("0.000123") && !downstream.contains(r#"\"cost\""#),
        "the platform amount must not appear in the downstream payload: {downstream}"
    );
    assert!(
        downstream.contains("data: [DONE]")
            && downstream.matches("chat.completion.chunk").count() == 3,
        "exactly the three model frames survive: {downstream}"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    let summary = fixture.request_summary(&request_id).await;
    assert_eq!(summary.record.status, "SUCCESS", "{summary:?}");
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_and_zen_persist_their_own_usage_ownership() {
    for (channel, api_id, content_type, body, expected) in [
        (
            ChannelType::Openrouter,
            ChannelApiId::ChatCompletions,
            "application/json",
            br#"{"id":"o","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":120,"completion_tokens":64,"total_tokens":184,"prompt_tokens_details":{"cached_tokens":32,"cache_write_tokens":16},"completion_tokens_details":{"reasoning_tokens":24},"cost":0.00042}}"#.as_slice(),
            vec![
                ("TOKEN", "INPUT", "UNCACHED", "STANDARD", 72),
                ("TOKEN", "INPUT", "READ", "STANDARD", 32),
                ("TOKEN", "INPUT", "WRITE", "STANDARD", 16),
                ("TOKEN", "OUTPUT", "NOT_APPLICABLE", "STANDARD", 64),
                ("TOKEN", "OUTPUT", "NOT_APPLICABLE", "REASONING", 24),
            ],
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            "application/json",
            br#"{"id":"z","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":40,"completion_tokens":12,"total_tokens":52,"prompt_tokens_details":{"cached_tokens":8}},"cost":"0.000123"}"#.as_slice(),
            vec![
                ("TOKEN", "INPUT", "UNCACHED", "STANDARD", 32),
                ("TOKEN", "INPUT", "READ", "STANDARD", 8),
                ("TOKEN", "OUTPUT", "NOT_APPLICABLE", "STANDARD", 12),
            ],
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::GenerateContent,
            "application/json",
            br#"{"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":"ok"}]}}],"usageMetadata":{"promptTokenCount":40,"candidatesTokenCount":12,"totalTokenCount":52,"cachedContentTokenCount":8},"cost":"0.000123"}"#.as_slice(),
            vec![
                ("TOKEN", "INPUT", "UNCACHED", "STANDARD", 32),
                ("TOKEN", "INPUT", "READ", "STANDARD", 8),
                ("TOKEN", "OUTPUT", "NOT_APPLICABLE", "STANDARD", 12),
            ],
        ),
    ] {
        let upstream = MockUpstream::spawn_raw(content_type, Bytes::from_static(body)).await;
        let fixture = ImageRouterFixture::new_for_conversation_api(
            &format!("usage-{channel:?}-{api_id:?}.sqlite"),
            channel,
            api_id,
            &upstream.base_url,
        )
        .await;
        let protocol = match api_id {
            ChannelApiId::GenerateContent => DownstreamProtocol::Gemini,
            _ => DownstreamProtocol::Openai,
        };
        let (response, request_id) = dispatch_public_conversation(&fixture, protocol, false).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{channel:?}/{api_id:?}: {body}");
        fixture
            .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let record = cyder_database::query::RequestQueryRepository::get_detail(
            fixture.database(),
            request_id.clone(),
        )
        .await
        .expect("the request is persisted");
        let quantities = record.billing.usage.clone();
        for (measure, direction, cache_kind, purpose, quantity) in expected.iter().copied() {
            assert!(
                quantities.iter().any(|row| serde_json::to_value(row.measure).unwrap() == measure
                    && serde_json::to_value(row.direction).unwrap() == direction
                    && serde_json::to_value(row.cache_kind).unwrap() == cache_kind
                    && serde_json::to_value(row.purpose).unwrap() == purpose
                    && row.quantity.map(|n|n.get()) == Some(quantity)),
                "{channel:?}/{api_id:?} is missing {measure}/{direction}/{cache_kind}/{purpose}={quantity}: {quantities:?}"
            );
        }
        // The contained components are never added to the total a second time.
        let input_total: i64 = quantities
            .iter()
            .filter(|row| serde_json::to_value(row.measure).unwrap() == "TOKEN" && serde_json::to_value(row.direction).unwrap() == "INPUT" && serde_json::to_value(row.purpose).unwrap() == "STANDARD")
            .filter_map(|row| row.quantity.map(|n|n.get()))
            .sum();
        assert_eq!(
            input_total,
            expected
                .iter()
                .filter(|(measure, direction, _, purpose, _)| *measure == "TOKEN"
                    && *direction == "INPUT"
                    && *purpose == "STANDARD")
                .map(|(_, _, _, _, quantity)| *quantity)
                .sum::<i64>(),
            "{channel:?}/{api_id:?} must bill each input component exactly once: {quantities:?}"
        );
        upstream.stop().await;
        fixture.close().await;
    }
}

/// One upstream `/images` JSON response with a single PNG result.
const OPENROUTER_IMAGES_JSON: &[u8] = br#"{
  "created": 1748372400,
  "data": [
    { "b64_json": "UE5HQllURVM=", "media_type": "image/png" }
  ],
  "usage": { "prompt_tokens": 0, "completion_tokens": 12, "total_tokens": 12, "cost": 0.01 }
}"#;

#[tokio::test]
async fn openrouter_images_materialize_to_one_json_route() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;
    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_JSON),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();

    // Generation: a tier size, the full spec vocabulary and provider routing.
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model": model,
                "prompt": "a synthetic test pattern",
                "n": 3,
                "size": "2K",
                "resolution": "2K",
                "aspect_ratio": "16:9",
                "quality": "max",
                "background": "opaque",
                "output_format": "svg",
                "output_compression": 100,
                "seed": 12345,
                "provider": {"only": ["example-provider"], "allow_fallbacks": true, "sort": "price"}
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    let diagnostics = if status == StatusCode::OK {
        Vec::new()
    } else {
        fixture.request_diagnostics(&request_id).await
    };
    // The upstream body is a synthetic PNG; the SVG request only proves the
    // spec is forwarded, never that the platform returned SVG.
    assert_eq!(
        status,
        StatusCode::OK,
        "{body}; diagnostics={diagnostics:?}"
    );
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, axum::http::Method::POST);
    assert_eq!(requests[0].path, "/api/v1/images");
    assert_eq!(requests[0].query, None);
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["n"], 3);
    assert_eq!(wire["size"], "2K");
    assert_eq!(wire["resolution"], "2K");
    assert_eq!(wire["aspect_ratio"], "16:9");
    assert_eq!(wire["quality"], "max");
    assert_eq!(wire["background"], "opaque");
    assert_eq!(wire["output_format"], "svg");
    assert_eq!(wire["output_compression"], 100);
    assert_eq!(wire["seed"], 12345);
    assert_eq!(wire["provider"]["sort"], "price");
    assert!(wire.get("input_references").is_none());
    assert!(wire.get("mask").is_none());
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    // A pixel size is authoritative and travels alone.
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "pattern", "size": "2048x2048"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    let wire: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(wire["size"], "2048x2048");
    assert!(wire.get("resolution").is_none() && wire.get("aspect_ratio").is_none());

    // Edit: URL and data-URL references map to one `input_references` array.
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model": model,
                "prompt": "repaint this scene",
                "images": [
                    {"image_url": "data:image/png;base64,aW5saW5lLXBuZy1ieXRlcw=="},
                    {"image_url": "https://images.example.invalid/source-photo.jpg"}
                ],
                "output_format": "png"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 3);
    let wire: Value = serde_json::from_slice(&requests[2].body).unwrap();
    assert_eq!(wire["input_references"].as_array().unwrap().len(), 2);
    assert_eq!(
        wire["input_references"][0]["image_url"]["url"],
        "data:image/png;base64,aW5saW5lLXBuZy1ieXRlcw=="
    );
    assert_eq!(
        wire["input_references"][1]["image_url"]["url"],
        "https://images.example.invalid/source-photo.jpg"
    );
    fixture
        .assert_native_terminal(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;

    // Multipart edit: inline bytes become one data URL without any extra call.
    let boundary = "cyder-integration";
    let mut multipart = Vec::new();
    for (name, filename, content_type, value) in [
        ("model", None, None, model.as_str()),
        ("prompt", None, None, "repaint this scene"),
        (
            "image[]",
            Some("first.png"),
            Some("image/png"),
            "first-bytes",
        ),
    ] {
        let disposition = match filename {
            Some(filename) => {
                format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"")
            }
            None => format!("Content-Disposition: form-data; name=\"{name}\""),
        };
        multipart.extend_from_slice(format!("--{boundary}\r\n{disposition}\r\n").as_bytes());
        if let Some(content_type) = content_type {
            multipart.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        multipart.extend_from_slice(b"\r\n");
        multipart.extend_from_slice(value.as_bytes());
        multipart.extend_from_slice(b"\r\n");
    }
    multipart.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let (response, request_id) = fixture
        .post_raw(
            "/openai/v1/images/edits",
            &format!("multipart/form-data; boundary={boundary}"),
            Bytes::from(multipart),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 4);
    let wire: Value = serde_json::from_slice(&requests[3].body).unwrap();
    assert_eq!(
        wire["input_references"][0]["image_url"]["url"],
        "data:image/png;base64,Zmlyc3QtYnl0ZXM="
    );
    fixture
        .assert_native_terminal(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;

    upstream.stop().await;
    fixture.close().await;
}

/// A four-format buffered response: one result per declared media type,
/// including SVG, plus the platform's own usage object.
const OPENROUTER_IMAGES_FORMATS_JSON: &[u8] = br#"{
  "created": 1748372400,
  "data": [
    { "b64_json": "UE5HQllURVM=", "media_type": "image/png" },
    { "b64_json": "SlBFR0JZVEVT", "media_type": "image/jpeg" },
    { "b64_json": "V0VCUEJZVEVT", "media_type": "image/webp" },
    { "b64_json": "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjwvc3ZnPg==", "media_type": "image/svg+xml" },
    { "b64_json": "VU5LTk9XTg==" }
  ],
  "usage": {
    "prompt_tokens": 12,
    "completion_tokens": 900,
    "total_tokens": 912,
    "prompt_tokens_details": { "cached_tokens": 4 },
    "cost": 0.031
  }
}"#;

#[tokio::test]
async fn openrouter_images_deliver_every_real_format_with_their_own_usage() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;

    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_FORMATS_JSON),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images-formats.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    // A metered image component freezes the request-declared spec before
    // dispatch; a free component has no price-selection contract to freeze.
    fixture.make_image_generation_metered(1_500_000).await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "four formats", "n": 4, "resolution": "1K"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);

    // Every payload keeps its own bytes and the platform's real media type; an
    // undetermined format stays undetermined instead of becoming PNG.
    let delivered = body;
    assert_eq!(delivered["data"].as_array().unwrap().len(), 5);
    assert_eq!(delivered["data"][0]["b64_json"], "UE5HQllURVM=");
    assert_eq!(delivered["data"][0]["media_type"], "image/png");
    assert_eq!(delivered["data"][1]["media_type"], "image/jpeg");
    assert_eq!(delivered["data"][2]["media_type"], "image/webp");
    assert_eq!(delivered["data"][3]["media_type"], "image/svg+xml");
    assert!(
        delivered["data"][4].get("media_type").is_none(),
        "a missing platform media type must never be guessed"
    );
    // The platform usage object is carried verbatim downstream.
    assert_eq!(delivered["usage"]["prompt_tokens"], 12);
    assert_eq!(delivered["usage"]["cost"], 0.031);

    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let results = record.billing.images.clone();
    assert_eq!(results.len(), 5);
    assert!(
        results
            .iter()
            .all(|result| serde_json::to_value(result.result_class).unwrap() == "FINAL")
    );
    // The request declared `1K`; the delivered results keep that tier as the
    // gateway-observed spec instead of inventing pixels from the SVG markup.
    assert!(results.iter().all(|result| {
        record.summary.display.channel_type.as_deref() == Some("OPENROUTER")
            && result
                .spec
                .as_ref()
                .and_then(|spec| spec.resolution.as_ref())
                .is_some_and(|label| {
                    label.value == "1K"
                        && label.source
                            == cyder_domain::usage::observation::ImageSpecSource::RequestDeclared
                })
            && result
                .spec
                .as_ref()
                .and_then(|spec| spec.dimensions.as_ref())
                .is_none()
    }));
    let quantities = record.billing.usage.clone();
    let quantity = |direction: &str, cache: &str, purpose: &str| {
        quantities
            .iter()
            .filter(|row| {
                serde_json::to_value(row.direction).unwrap() == direction
                    && serde_json::to_value(row.cache_kind).unwrap() == cache
                    && serde_json::to_value(row.purpose).unwrap() == purpose
            })
            .filter_map(|row| row.quantity.map(|n| n.get()))
            .next()
    };
    // cached_tokens is a real partition of prompt_tokens, never an extra charge.
    assert_eq!(quantity("INPUT", "READ", "STANDARD"), Some(4));
    assert_eq!(quantity("INPUT", "UNCACHED", "STANDARD"), Some(8));
    assert_eq!(quantity("OUTPUT", "NOT_APPLICABLE", "STANDARD"), Some(900));
    // The platform `cost` never becomes a token quantity.
    assert!(
        quantities
            .iter()
            .all(|row| row.quantity.map(|n| n.get()) != Some(31)
                && row.quantity.map(|n| n.get()) != Some(310)),
        "{quantities:?}"
    );

    upstream.stop().await;
    fixture.close().await;
}

/// A buffered response whose declared format cannot be delivered.
const OPENROUTER_IMAGES_UNDELIVERABLE_JSON: &[u8] = br#"{
  "created": 1748372400,
  "data": [
    { "b64_json": "UE5HQllURVM=", "media_type": "image/png" },
    { "b64_json": "bm90LWFuLWltYWdl", "media_type": "text/html" }
  ],
  "usage": { "prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3 }
}"#;

#[tokio::test]
async fn openrouter_images_undeliverable_output_keeps_execution_facts() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;

    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_UNDELIVERABLE_JSON),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images-undeliverable.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "not an image", "n": 2}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert!(
        !status.is_success(),
        "a payload the downstream contract cannot express must not be relayed: {body}"
    );
    // The one dispatch really happened and is fully recorded: no reselection,
    // no retry, and the raw upstream body stays visible to the operator.
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "ERROR", true)
        .await;
    // The failure is a downstream-delivery fact, not a pre-dispatch refusal.
    let record = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    assert_eq!(record.summary.record.status, "ERROR");
    // A response-decode refusal after dispatch is an upstream-stage fact in the
    // current mapping: the gateway never delivered a body downstream.
    assert_eq!(
        serde_json::to_value(record.detail.terminal_stage).unwrap(),
        "UPSTREAM"
    );
    // The raw upstream body stays captured for the operator even though the
    // gateway refused to relay it.
    let upstream_body = crate::proxy::direct_execution_regression::images::read_artifact_identity(
        fixture.app_state(),
        &request_id,
        cyder_domain::request_evidence::ArtifactKind::UpstreamResponse,
    )
    .await;
    assert_eq!(upstream_body.as_ref(), OPENROUTER_IMAGES_UNDELIVERABLE_JSON);

    upstream.stop().await;
    fixture.close().await;
}

/// The platform's stream: two previews, three `completed` events of which one
/// is a verbatim replay, and a `[DONE]` terminator.
const OPENROUTER_IMAGES_STREAM: &[u8] = include_bytes!(
    "../../../crates/transform/src/transform/testdata/zen_sources/openrouter-images-stream.sse"
);

/// A provider that ignored `stream: true` and answered with one buffered body.
const OPENROUTER_IMAGES_BUFFERED: &[u8] = include_bytes!(
    "../../../crates/transform/src/transform/testdata/zen_sources/openrouter-images-buffered-json.json"
);

/// The recorded OpenRouter Chat answer with a text answer plus one inline and
/// one remote generated image.
const OPENROUTER_CHAT_IMAGES: &[u8] = include_bytes!(
    "../../../crates/transform/src/transform/testdata/zen_sources/openrouter-chat-response.json"
);

fn chat_image_capabilities() -> cyder_domain::model::ModelCapabilitySet {
    cyder_domain::model::ModelCapabilitySet::from_array([
        cyder_domain::model::ModelCapability::Conversation,
        cyder_domain::model::ModelCapability::ConversationImageOutput,
    ])
}

async fn openrouter_chat_image_fixture(
    name: &str,
    base_url: &str,
    capabilities: cyder_domain::model::ModelCapabilitySet,
) -> ImageRouterFixture {
    ImageRouterFixture::new_for_conversation_api_with_capabilities(
        name,
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        base_url,
        capabilities,
    )
    .await
}

#[tokio::test]
async fn openrouter_chat_native_image_output_crosses_the_real_router_once() {
    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_CHAT_IMAGES),
    )
    .await;
    let fixture = openrouter_chat_image_fixture(
        "openrouter-chat-images.sqlite",
        &upstream.base_url,
        chat_image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({
                "model": model,
                "messages": [{"role": "user", "content": "draw something"}],
                "modalities": ["image", "text"]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    // The request keeps the platform's own modality carrier.
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["modalities"], json!(["image", "text"]));
    // The native carrier is delivered without being renamed or dropped.
    let images = body
        .pointer("/choices/0/message/images")
        .and_then(Value::as_array)
        .expect("the delivered answer keeps its native image carrier");
    assert_eq!(images.len(), 2);
    assert_eq!(
        images[0]["image_url"]["url"],
        "data:image/png;base64,aGVsbG8tc3ludGhldGljLXBuZw=="
    );
    assert_eq!(
        images[1]["image_url"]["url"],
        "https://images.example.invalid/generated-2.png"
    );
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    // One main component carries the image output; no hosted-tool component is
    // invented for a native chat image.
    let record = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    assert!(
        !quantities.is_empty() && record.tools.is_empty(),
        "native chat images stay on the main component: {quantities:?}"
    );
    // The per-image fact is real delivered output, so it is recorded exactly
    // like a Gemini native image: on the primary component, decoded by the
    // gateway, and never as an independent Images operation.
    assert!(
        quantities.iter().any(|row| {
            record.tools.is_empty()
                && serde_json::to_value(row.measure).unwrap() == "IMAGE"
                && serde_json::to_value(row.direction).unwrap() == "OUTPUT"
                && serde_json::to_value(row.purpose).unwrap() == "FINAL_IMAGE"
                && row.quantity.map(|n| n.get()) == Some(2)
        }),
        "the two native chat images must be counted per image: {quantities:?}"
    );
    let results = record.billing.images.clone();
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(
        results.iter().all(|result| {
            record.tools.is_empty()
                && serde_json::to_value(result.result_class).unwrap() == "FINAL"
                && serde_json::to_value(result.source).unwrap() == "GATEWAY_DECODED"
                && result.downstream_materialized
                && result.result_id.starts_with(&format!(
                    "{}:{}",
                    "gateway.output".len(),
                    "gateway.output"
                ))
        }),
        "{results:?}"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_chat_image_output_is_refused_before_dispatch_when_it_cannot_be_carried() {
    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_CHAT_IMAGES),
    )
    .await;
    let model_capable = chat_image_capabilities();
    let conversation_only = cyder_domain::model::ModelCapabilitySet::from_array([
        cyder_domain::model::ModelCapability::Conversation,
    ]);

    // Every case below enters through the only protocol that can express the
    // intent; the planner's cross-protocol gate is covered by its own unit test.
    let cases: Vec<(
        &str,
        cyder_domain::model::ModelCapabilitySet,
        DownstreamProtocol,
        bool,
        Value,
    )> = vec![
        (
            "openrouter-chat-images-stream.sqlite",
            model_capable.clone(),
            DownstreamProtocol::Openai,
            true,
            json!({"modalities": ["image", "text"]}),
        ),
        (
            "openrouter-chat-images-capability.sqlite",
            conversation_only,
            DownstreamProtocol::Openai,
            false,
            json!({"modalities": ["image", "text"]}),
        ),
        (
            "openrouter-chat-images-modalities.sqlite",
            model_capable.clone(),
            DownstreamProtocol::Openai,
            false,
            json!({"modalities": ["image", "audio"]}),
        ),
    ];
    for (name, capabilities, protocol, stream, extra) in cases {
        let fixture = openrouter_chat_image_fixture(name, &upstream.base_url, capabilities).await;
        let model = fixture.requested_model().to_owned();
        let mut body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "draw something"}],
            "stream": stream
        });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(protocol, DownstreamProtocol::Openai);
        let (response, request_id) = fixture.post_json("/openai/v1/chat/completions", body).await;
        let (status, body) = consume(response).await;
        assert!(
            !status.is_success(),
            "{name} must be refused before dispatch: {body}"
        );
        assert_eq!(
            upstream.requests().await.len(),
            0,
            "{name} must not reach the platform"
        );
        let diagnostics = fixture.request_diagnostics(&request_id).await;
        let _ = diagnostics;
        fixture.close().await;
    }

    // The same model and contract still work for a text-only request.
    let fixture = openrouter_chat_image_fixture(
        "openrouter-chat-text.sqlite",
        &upstream.base_url,
        chat_image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({
                "model": fixture.requested_model(),
                "messages": [{"role": "user", "content": "hi"}],
                "modalities": ["text"]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    fixture.close().await;
    upstream.stop().await;
}

/// Publishing four Conversation entries never grants independent images. The
/// Gemini-shaped Zen entry reuses a request contract that also describes image
/// generation and editing, so this test pins both halves: the registry
/// publishes Conversation only, and a Zen model that nevertheless declares
/// image capability has no legal entry and is refused before any dispatch.
#[tokio::test]
async fn zen_publishes_conversation_only_and_refuses_independent_images_without_dispatch() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;
    use cyder_domain::enums::RequestOperation;

    for api in ChannelType::OpencodeZen.definition().apis {
        assert_eq!(
            api.implemented_operations().to_vec(),
            vec![RequestOperation::Conversation],
            "{:?} must publish the Conversation operation only",
            api.id
        );
    }

    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_JSON),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "zen-images.sqlite",
        ChannelType::OpencodeZen,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model": fixture.requested_model(),
                "prompt": "OpenCode Zen has no independent image entry"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert!(status.is_client_error(), "{body}");
    assert!(
        upstream.requests().await.is_empty(),
        "OpenCode Zen must not receive an image dispatch"
    );
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "ERROR", false)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_images_stream_delivers_formats_and_counts_each_fact_once() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;

    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        Bytes::from_static(OPENROUTER_IMAGES_STREAM),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images-stream.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "stream four formats", "n": 2, "stream": true}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    // The upstream stream is forwarded with its own format facts intact.
    let events = body["raw"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str::<Value>(data).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 5);
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "image_generation.partial_image")
            .count(),
        2
    );
    let completed = events
        .iter()
        .filter(|event| event["type"] == "image_generation.completed")
        .collect::<Vec<_>>();
    assert_eq!(completed.len(), 3);
    assert_eq!(completed[0]["media_type"], "image/png");
    assert_eq!(completed[2]["media_type"], "image/svg+xml");

    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let results = record.billing.images.clone();
    // Two distinct payloads; the replayed terminal event is one fact.
    assert_eq!(results.len(), 2);
    assert!(
        results.iter().all(
            |result| serde_json::to_value(result.result_class).unwrap() == "FINAL"
                && serde_json::to_value(result.source).unwrap() == "STREAM_EVENT"
                && result.result_id.starts_with(&format!(
                    "{}:{}",
                    "openrouter.images.stream".len(),
                    "openrouter.images.stream"
                ))
        )
    );
    let quantities = record.billing.usage.clone();
    let quantity = |direction: &str, cache: &str, purpose: &str| {
        quantities
            .iter()
            .filter(|row| {
                serde_json::to_value(row.direction).unwrap() == direction
                    && serde_json::to_value(row.cache_kind).unwrap() == cache
                    && serde_json::to_value(row.purpose).unwrap() == purpose
            })
            .filter_map(|row| row.quantity.map(|n| n.get()))
            .next()
    };
    // The platform's cumulative usage is applied exactly once, not summed over
    // the three terminal events.
    assert_eq!(quantity("INPUT", "AGGREGATE", "STANDARD"), Some(16));
    assert_eq!(quantity("OUTPUT", "NOT_APPLICABLE", "STANDARD"), Some(300));

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_buffered_json_for_stream_becomes_one_terminal_sse() {
    use crate::proxy::direct_execution_regression::images::{
        image_capabilities, read_artifact_identity,
    };

    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_BUFFERED),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images-buffered-stream.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "buffered", "stream": true}),
        )
        .await;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Exactly one dispatch: the gateway reuses the already-read body.
    assert_eq!(upstream.requests().await.len(), 1);
    assert!(
        content_type.starts_with("text/event-stream"),
        "{content_type}"
    );
    let text = body["raw"].as_str().unwrap_or_default();
    assert!(text.ends_with("data: [DONE]\n\n"), "{text}");
    let events = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str::<Value>(data).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|event| {
        event["type"] == "image_generation.completed" && event["created"] == 1748372430
    }));
    assert_eq!(events[0]["media_type"], "image/png");
    assert_eq!(events[1]["media_type"], "image/svg+xml");
    // No preview or progress frame is invented for a buffered answer.
    assert!(!text.contains("partial_image"));
    assert_eq!(events[1]["usage"]["completion_tokens"], 512);

    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let results = record.billing.images.clone();
    assert_eq!(results.len(), 2);
    let quantities = record.billing.usage.clone();
    let output = quantities
        .iter()
        .filter(|row| {
            serde_json::to_value(row.direction).unwrap() == "OUTPUT"
                && serde_json::to_value(row.cache_kind).unwrap() == "NOT_APPLICABLE"
        })
        .filter_map(|row| row.quantity.map(|n| n.get()))
        .next();
    // The buffered usage is counted once even though the downstream is SSE.
    assert_eq!(output, Some(512));

    // The upstream stage keeps the platform's original JSON; the downstream
    // stage stores the SSE the caller actually received.
    let upstream_body = read_artifact_identity(
        fixture.app_state(),
        &request_id,
        cyder_domain::request_evidence::ArtifactKind::UpstreamResponse,
    )
    .await;
    assert_eq!(upstream_body.as_ref(), OPENROUTER_IMAGES_BUFFERED);
    let downstream_body = read_artifact_identity(
        fixture.app_state(),
        &request_id,
        cyder_domain::request_evidence::ArtifactKind::DownstreamResponse,
    )
    .await;
    assert!(
        downstream_body
            .windows(b"image_generation.completed".len())
            .any(|window| window == b"image_generation.completed"),
        "the downstream artifact must hold the delivered SSE"
    );
    assert!(
        !downstream_body
            .windows(b"\"_fixture\"".len())
            .any(|window| window == b"\"_fixture\""),
        "the downstream artifact must not be the upstream JSON fixture"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_images_stream_error_keeps_execution_facts() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;

    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        Bytes::from_static(include_bytes!(
            "../../../crates/transform/src/transform/testdata/zen_sources/openrouter-images-stream-error.sse"
        )),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images-stream-error.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "will fail", "stream": true}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    // The stream failed after the headers committed: the platform's error frame
    // was delivered and the body terminates as an error instead of inventing an
    // image or a success terminal.
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    assert!(
        body.is_err(),
        "a failed image stream must not end like a delivered one"
    );
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "ERROR", true)
        .await;
    let record = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let results = record.billing.images.clone();
    assert!(
        results.is_empty(),
        "a failed stream must not persist an image result: {results:?}"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_invalid_image_stream_payload_is_terminal_failure() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;

    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        Bytes::from_static(
            b"data: {\"type\":\"image_generation.completed\",\"b64_json\":\"not-base64\",\"media_type\":\"image/png\"}\n\ndata: [DONE]\n\n",
        ),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-invalid-image-stream.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "invalid", "stream": true}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let delivered = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    let delivered = String::from_utf8_lossy(&delivered);
    assert!(!delivered.contains("not-base64"), "{delivered}");
    assert!(!delivered.contains("data: [DONE]"), "{delivered}");
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "ERROR", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn model_update_materializes_new_free_billing_scene_before_catalog_reload() {
    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(include_bytes!(
            "../../../crates/transform/src/transform/testdata/zen_sources/openrouter-embeddings-response.json"
        )),
    )
    .await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "model-update-billing-profile.sqlite",
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let public_name = fixture
        .requested_model()
        .split_once('/')
        .expect("direct model namespace")
        .1
        .to_owned();
    let updated = fixture
        .app_state()
        .admin()
        .model
        .update_model(
            fixture.physical_model_id(),
            crate::service::admin::model::UpdateModelInput {
                expected_revision: 0,
                draft: CapabilityModelDraft {
                    public_name,
                    upstream_model_name: "upstream-image-model".to_owned(),
                    is_enabled: true,
                    direct_access_enabled: true,
                    capabilities: ModelCapabilitySet::from_array([
                        ModelCapability::Conversation,
                        ModelCapability::Embedding,
                    ]),
                    default_image_tool_model_id: None,
                },
            },
        )
        .await
        .expect("model update with a new billing scene");
    assert_eq!(updated.billing_profiles.len(), 2);
    assert!(updated.billing_profiles.iter().all(|profile| {
        profile.accounting_mode == cyder_domain::cost::accounting::AccountingMode::CostOnly
            && profile.rate_card_id.is_none()
    }));
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model": fixture.requested_model(), "input": "hello"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_native_terminal(&request_id, "EMBEDDING", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn openrouter_images_refuse_unsupported_specs_with_zero_upstream_calls() {
    use crate::proxy::direct_execution_regression::images::image_capabilities;
    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_JSON),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "openrouter-images-refusal.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let model = fixture.requested_model().to_owned();
    for (label, operation, body) in [
        (
            "mask",
            "edits",
            json!({
                "model": model,
                "prompt": "p",
                "images": [{"image_url": "data:image/png;base64,eA=="}],
                "mask": {"image_url": "data:image/png;base64,bQ=="}
            }),
        ),
        (
            "file_id",
            "edits",
            json!({"model": model, "prompt": "p", "images": [{"file_id": "file-synthetic-1"}]}),
        ),
        (
            "hosted url request",
            "generations",
            json!({"model": model, "prompt": "p", "response_format": "url"}),
        ),
        (
            "pixel size with a tier",
            "generations",
            json!({"model": model, "prompt": "p", "size": "2048x2048", "resolution": "1K"}),
        ),
        (
            "unknown quality",
            "generations",
            json!({"model": model, "prompt": "p", "quality": "ultra"}),
        ),
        (
            "transparent without an alpha format",
            "generations",
            json!({"model": model, "prompt": "p", "background": "transparent", "output_format": "jpeg"}),
        ),
        (
            "n above the declared bound",
            "generations",
            json!({"model": model, "prompt": "p", "n": 11}),
        ),
        (
            "unknown routing key",
            "generations",
            json!({"model": model, "prompt": "p", "provider": {"models": ["x"]}}),
        ),
        (
            "unknown extension field",
            "generations",
            json!({"model": model, "prompt": "p", "preset": "example"}),
        ),
    ] {
        let (response, _) = fixture
            .post_json(&format!("/openai/v1/images/{operation}"), body)
            .await;
        let (status, body) = consume(response).await;
        assert_ne!(status, StatusCode::OK, "{label}: {body}");
    }
    assert!(
        upstream.requests().await.is_empty(),
        "a refused image spec must never reach the upstream"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn native_key_owner_group_reaches_the_channel_exactly_once() {
    use cyder_database::user::UserKeyRepository;
    let database =
        cyder_database::TestDatabase::new_sqlite_default("native-router-group.sqlite").await;
    let upstream = MockUpstream::spawn_raw("application/json", Bytes::from_static(CHAT_JSON)).await;
    let fixture = ImageRouterFixture::new_with_database_for_conversation_api(
        database,
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let model = fixture.requested_model().to_owned();

    let membership = fixture
        .app_state()
        .user_group_admin()
        .membership(fixture.downstream_user_id())
        .await
        .unwrap();
    fixture.revoke_group_access().await;
    let (denied, _) = fixture
        .post_json_with_key(
            fixture.downstream_key(),
            "/openai/v1/chat/completions",
            json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}),
        )
        .await;
    let (denied_status, denied_body) = consume(denied).await;
    assert_eq!(denied_status, StatusCode::FORBIDDEN, "{denied_body}");
    assert!(
        upstream.requests().await.is_empty(),
        "a Key whose owner has no group access must never reach upstream"
    );

    let key = UserKeyRepository::get_by_id(fixture.database(), fixture.downstream_key_id())
        .await
        .expect("native Key has its current User owner");
    let revision = fixture
        .app_state()
        .user_model_access()
        .trusted_lease()
        .await
        .unwrap()
        .access_state_id();
    fixture
        .app_state()
        .user_group_admin()
        .patch_members(
            key.user_id,
            cyder_domain::user_group::MembershipDelta {
                add_group_ids: membership.group_ids,
                remove_group_ids: vec![],
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .expect("native Key owner receives explicit group access");

    assert_ne!(
        fixture
            .app_state()
            .user_model_access()
            .trusted_lease()
            .await
            .unwrap()
            .access_state_id(),
        revision
    );
    let (allowed, request_id) = fixture
        .post_json_with_key(
            fixture.downstream_key(),
            "/openai/v1/chat/completions",
            json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}),
        )
        .await;
    let (allowed_status, allowed_body) = consume(allowed).await;
    assert_eq!(allowed_status, StatusCode::OK, "{allowed_body}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1, "the granted Key dispatches exactly once");
    assert_eq!(requests[0].path, "/api/v1/chat/completions");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer image-provider-secret"
    );

    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let request = fixture.request_summary(&request_id).await;
    assert_eq!(request.record.api_key_id, Some(fixture.downstream_key_id()));
    assert_eq!(request.record.request_id, request_id);
    let page = cyder_database::query::RequestQueryRepository::list_cursor(
        fixture.database(),
        cyder_database::query::RequestFilters::default(),
        i64::MAX,
        None,
        None,
        10,
    )
    .await
    .expect("committed evidence lists through the native query");
    assert!(
        page.items
            .iter()
            .any(|item| item.record.request_id == request_id
                && item.record.api_key_id == Some(fixture.downstream_key_id())),
        "the granted Key request must be listed"
    );
    upstream.stop().await;
    fixture.close().await;
}
