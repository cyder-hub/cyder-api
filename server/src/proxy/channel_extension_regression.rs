//! Full Router regression for the R10.6/R10.8 channel extensions.
//!
//! These tests deliberately enter through the four public protocol surfaces,
//! use the current authentication/catalog path, dispatch to a loopback mock,
//! and then read the persisted V17 graph. They do not call transform helpers
//! directly and they never contact a real provider.

use axum::{body::Bytes, http::StatusCode};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelType},
    enums::DownstreamProtocol,
};
use serde_json::{Value, json};

use super::direct_execution_regression::images::{ImageRouterFixture, MockUpstream, consume};

const CHAT_JSON: &[u8] = br#"{
  "id":"chatcmpl-matrix","object":"chat.completion","created":1,
  "model":"upstream-image-model",
  "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
  "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
}"#;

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

fn upstream_response(api_id: ChannelApiId, stream: bool) -> (&'static str, &'static [u8]) {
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
                    "/responses/v1/responses",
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
async fn all_48_new_channel_conversation_cells_cross_the_real_router_once() {
    let targets = [
        (ChannelType::Cliproxyapi, ChannelApiId::ChatCompletions),
        (ChannelType::Cliproxyapi, ChannelApiId::Responses),
        (ChannelType::Cliproxyapi, ChannelApiId::Messages),
        (ChannelType::Cliproxyapi, ChannelApiId::GenerateContent),
        (ChannelType::Siliconflow, ChannelApiId::ChatCompletions),
        (ChannelType::Siliconflow, ChannelApiId::Messages),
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
                &format!("r106-r108-matrix-{channel:?}-{api_id:?}-{stream}.sqlite"),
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
                    summary.status, "SUCCESS",
                    "persisted status for {channel:?}/{api_id:?}/{protocol:?}/stream={stream}: {summary:?}"
                );
                fixture
                    .assert_v17(&request_id, "CONVERSATION", "SUCCESS", true)
                    .await;
                cells += 1;
            }

            let requests = upstream.requests().await;
            assert_eq!(requests.len(), protocols.len());
            for request in requests {
                assert_eq!(request.method, axum::http::Method::POST);
                assert_eq!(request.path, expected_upstream_path(api_id, stream));
                assert_eq!(
                    request.headers.get("authorization").unwrap(),
                    "Bearer r102-image-provider-secret"
                );
                assert!(!request.headers.contains_key("x-goog-api-key"));
                assert!(!request.headers.contains_key("x-api-key"));
                if api_id == ChannelApiId::GenerateContent {
                    assert_eq!(request.query.as_deref(), stream.then_some("alt=sse"));
                } else {
                    assert_eq!(request.query, None);
                    let wire: Value = serde_json::from_slice(&request.body).unwrap();
                    assert_eq!(wire["model"], "upstream-image-model");
                    assert_eq!(wire["stream"], stream);
                }
            }
            upstream.stop().await;
            fixture.close().await;
        }
    }
    assert_eq!(cells, 48);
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
        "r106-cli-patch-no-reselection.sqlite",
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
        .assert_v17(&request_id, "CONVERSATION", "ERROR", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires the dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database; run sequentially"]
async fn postgres_new_channel_router_persists_one_v17_graph() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL 17 database");
    cyder_database::TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_schema_test",
        "postgres",
    );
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
        .assert_v17(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}
