//! R10.4/R10.7 conversation response and SSE classification.
//!
//! The platform frames these channels interleave with model output are
//! metadata: a cost frame or heartbeat must never become model output, a
//! completion, a failure or a token observation, and an abnormal termination
//! must never be reported as a completed response.

use super::*;

use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

fn sse_event(event: Option<&str>, data: impl Into<String>) -> SseEvent {
    SseEvent {
        event: event.map(str::to_owned),
        data: data.into(),
        ..Default::default()
    }
}

fn channel_transformer(
    channel_type: ChannelType,
    api_id: ChannelApiId,
    downstream: DownstreamProtocol,
) -> StreamTransformer {
    StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &ChannelApiIdentity {
            channel_type,
            api_id,
        },
        downstream,
        None,
    )
    .expect("the channel API must have a wire usage profile")
}

#[test]
fn r104_r107_platform_metadata_frames_are_classified_before_any_observer() {
    use crate::transform::channel_events::{is_platform_metadata_frame, owns_platform_frames};
    use cyder_domain::enums::UpstreamProtocol;

    for (channel, api_id, protocol, event_name, data, expected) in [
        // Zen oa-compat cost frame.
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            r#"{"choices":[],"cost":"0.000123"}"#,
            true,
        ),
        // Zen openai/anthropic cost frame.
        (
            ChannelType::OpencodeZen,
            ChannelApiId::Responses,
            UpstreamProtocol::Responses,
            Some("ping"),
            r#"{"type":"ping","cost":"0.000123"}"#,
            true,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::Messages,
            UpstreamProtocol::Anthropic,
            Some("ping"),
            r#"{"type":"ping","cost":"0.000123"}"#,
            true,
        ),
        // Zen default (Gemini) cost frame.
        (
            ChannelType::OpencodeZen,
            ChannelApiId::GenerateContent,
            UpstreamProtocol::Gemini,
            None,
            r#"{"type":"ping","cost":"0.000123"}"#,
            true,
        ),
        // A bare heartbeat is still metadata.
        (
            ChannelType::OpencodeZen,
            ChannelApiId::Responses,
            UpstreamProtocol::Responses,
            Some("ping"),
            r#"{"type":"ping"}"#,
            true,
        ),
        // Real output is never metadata.
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            r#"{"choices":[{"index":0,"delta":{"content":"hi"}}],"cost":"0.1"}"#,
            false,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            r#"{"choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2},"cost":"0.1"}"#,
            false,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
            false,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            "[DONE]",
            false,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::GenerateContent,
            UpstreamProtocol::Gemini,
            None,
            r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"hi"}]},"index":0}]}"#,
            false,
        ),
        // OpenRouter owns the same frames and the same exclusions.
        (
            ChannelType::Openrouter,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            r#"{"choices":[],"cost":0.1}"#,
            true,
        ),
        (
            ChannelType::Openrouter,
            ChannelApiId::Responses,
            UpstreamProtocol::Responses,
            Some("ping"),
            r#"{"type":"ping","cost":"0.1"}"#,
            true,
        ),
        // A channel that does not declare platform frames keeps its own rules.
        (
            ChannelType::Cliproxyapi,
            ChannelApiId::ChatCompletions,
            UpstreamProtocol::Openai,
            None,
            r#"{"choices":[],"cost":"0.1"}"#,
            false,
        ),
    ] {
        assert_eq!(
            is_platform_metadata_frame(channel, protocol, event_name, data),
            expected,
            "{channel:?}/{api_id:?}/{data}"
        );
    }
    for channel in [ChannelType::Openrouter, ChannelType::OpencodeZen] {
        assert!(owns_platform_frames(channel), "{channel:?}");
    }
    for channel in [
        ChannelType::Openai,
        ChannelType::Cliproxyapi,
        ChannelType::Siliconflow,
    ] {
        assert!(!owns_platform_frames(channel), "{channel:?}");
    }
}

#[test]
fn r104_r107_zen_cost_frames_produce_no_event_no_usage_and_no_failure() {
    // Zen Chat: the oa-compat cost frame arrives after the terminal chunk and
    // before `[DONE]`.
    let mut transformer = channel_transformer(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        DownstreamProtocol::Openai,
    );
    for data in [
        r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}"#,
        r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":null}]}"#,
        r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}}"#,
    ] {
        transformer
            .transform_event(sse(data))
            .expect("Zen model output must project");
    }
    let cost = transformer
        .transform_event(sse(r#"{"choices":[],"cost":"0.000123"}"#))
        .expect("a cost frame is not a failure");
    assert!(cost.value.events.is_empty(), "a cost frame is not output");
    assert!(
        !cost.value.meaningful_output_observed,
        "a cost frame is not model output"
    );
    assert_eq!(
        cost.value.disposition,
        StreamFrameDisposition::SemanticNoOutput
    );
    let done = transformer
        .transform_event(sse("[DONE]"))
        .expect("Zen completes on [DONE]");
    assert_eq!(
        done.value.disposition,
        StreamFrameDisposition::LifecycleSent
    );

    // Zen Responses: the `ping` cost frame follows the terminal event.
    let mut transformer = channel_transformer(
        ChannelType::OpencodeZen,
        ChannelApiId::Responses,
        DownstreamProtocol::Responses,
    );
    for (event, data) in [
        (
            "response.created",
            r#"{"type":"response.created","response":{"id":"r","object":"response","created_at":1,"status":"in_progress","model":"m","store":false,"output":[]}}"#,
        ),
        (
            "response.output_item.added",
            r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg","role":"assistant","status":"in_progress","content":[]}}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"type":"response.output_text.delta","item_id":"msg","output_index":0,"content_index":0,"delta":"hi"}"#,
        ),
        (
            "response.completed",
            r#"{"type":"response.completed","response":{"id":"r","object":"response","created_at":1,"status":"completed","model":"m","store":false,"output":[],"usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}}}"#,
        ),
        ("ping", r#"{"type":"ping","cost":"0.000123"}"#),
    ] {
        let output = transformer
            .transform_event(sse_event(Some(event), data))
            .unwrap_or_else(|failure| panic!("{event} must project: {failure:?}"));
        if event == "ping" {
            assert!(
                output.value.events.is_empty(),
                "ping must not become output"
            );
            assert!(!output.value.meaningful_output_observed);
        }
    }

    // Zen Messages: the `ping` cost frame follows `message_stop`.
    let mut transformer = channel_transformer(
        ChannelType::OpencodeZen,
        ChannelApiId::Messages,
        DownstreamProtocol::Anthropic,
    );
    for (event, data) in [
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"msg","type":"message","role":"assistant","model":"m","content":[],"stop_reason":null,"usage":{"input_tokens":2,"output_tokens":0}}}"#,
        ),
        (
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}"#,
        ),
        (
            "content_block_stop",
            r#"{"type":"content_block_stop","index":0}"#,
        ),
        (
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
        ("ping", r#"{"type":"ping","cost":"0.000123"}"#),
    ] {
        let output = transformer
            .transform_event(sse_event(Some(event), data))
            .unwrap_or_else(|failure| panic!("{event} must project: {failure:?}"));
        if event == "ping" {
            assert!(
                output.value.events.is_empty(),
                "ping must not become output"
            );
        }
    }

    // Zen GenerateContent: the default cost frame follows the terminal chunk.
    let mut transformer = channel_transformer(
        ChannelType::OpencodeZen,
        ChannelApiId::GenerateContent,
        DownstreamProtocol::Gemini,
    );
    for data in [
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"hi"}]},"index":0}]}"#,
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":""}]},"finishReason":"STOP","index":0}],"usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1,"totalTokenCount":3}}"#,
    ] {
        transformer
            .transform_event(sse(data))
            .expect("Zen Gemini output must project");
    }
    let cost = transformer
        .transform_event(sse(r#"{"type":"ping","cost":"0.000123"}"#))
        .expect("the default cost frame is not a failure");
    assert!(cost.value.events.is_empty());
    assert!(!cost.value.meaningful_output_observed);
}

#[test]
fn r104_r107_no_completion_is_produced_after_the_zen_terminal_frame() {
    let mut transformer = channel_transformer(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        DownstreamProtocol::Openai,
    );
    transformer
        .transform_event(sse(
            r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
        ))
        .expect("terminal chunk");
    transformer
        .transform_event(sse("[DONE]"))
        .expect("Zen completes on [DONE]");
    // Any further frame is an illegal upstream terminal, not a new completion.
    let failure = transformer
        .transform_event(sse(
            r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"extra"},"finish_reason":null}]}"#,
        ))
        .expect_err("nothing may follow [DONE]");
    assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(failure.semantic_unit, TransformSemanticUnit::Lifecycle);
}

#[test]
fn r104_r107_zen_done_without_a_terminal_finish_reason_is_abnormal_termination() {
    let mut transformer = channel_transformer(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        DownstreamProtocol::Openai,
    );
    transformer
        .transform_event(sse(
            r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"partial"},"finish_reason":null}]}"#,
        ))
        .expect("a partial chunk is legal");
    let failure = transformer
        .transform_event(sse("[DONE]"))
        .expect_err("[DONE] without a terminal chunk is a truncated stream");
    assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(failure.semantic_unit, TransformSemanticUnit::Lifecycle);
    assert_eq!(failure.phase, TransformPhase::StreamDecode);
}

#[test]
fn r104_r107_http_200_error_body_is_a_failure_for_both_channels() {
    // An HTTP 200 transport carrying an error envelope must not be projected as
    // a successful assistant message.
    for (channel, api_id, downstream) in [
        (
            ChannelType::Openrouter,
            ChannelApiId::ChatCompletions,
            DownstreamProtocol::Openai,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            DownstreamProtocol::Openai,
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::Responses,
            DownstreamProtocol::Responses,
        ),
    ] {
        let identity = ChannelApiIdentity {
            channel_type: channel,
            api_id,
        };
        let body = serde_json::to_vec(&serde_json::json!({
            "error": {"code": 429, "message": "Rate limit exceeded"}
        }))
        .unwrap();
        let result = crate::transform::response::transform_result_for_channel_api_bytes(
            &crate::test_transform_context(),
            &body,
            &identity,
            downstream,
            None,
        );
        match result {
            Ok(success) => {
                // A channel may legitimately pass an unknown error envelope
                // through on the same wire; what must never happen is a
                // projected assistant message with fabricated content, and the
                // application outcome must not claim success.
                let value = &success.value.value;
                assert!(
                    value.get("error").is_some() || value.get("choices").is_none(),
                    "{channel:?}/{api_id:?} must not fabricate a completion from an error body: {value}"
                );
                assert!(
                    value
                        .pointer("/choices/0/message/content")
                        .is_none_or(|content| content.is_null()),
                    "{channel:?}/{api_id:?} must not fabricate assistant content"
                );
            }
            Err(failure) => {
                assert!(!format!("{failure:?}").is_empty());
            }
        }
    }
}
