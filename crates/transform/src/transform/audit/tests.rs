use serde_json::json;

use super::*;
use crate::transform::{TransformFailureOrigin, transform_request_data, transform_result};

fn has_action(summary: &super::super::TransformOutcomeSummary, action: TransformAction) -> bool {
    summary.facts.iter().any(|fact| fact.action == action)
}

fn has_reason(
    summary: &super::super::TransformOutcomeSummary,
    reason: TransformReasonCode,
) -> bool {
    summary.facts.iter().any(|fact| fact.reason_code == reason)
}

#[test]
fn adapter_audit_openai_covers_all_non_stream_outcome_classes() {
    let lossless = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "messages": [{"role": "user", "content": "hello"}]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("ordinary OpenAI text must convert");
    assert!(has_reason(
        &lossless.summary,
        TransformReasonCode::LosslessConversion
    ));

    let minor = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "messages": [{"role": "user", "content": "hello"}],
            "user": "operator-tag"
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("non-semantic OpenAI user metadata may be dropped");
    assert!(minor.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.semantic_unit == TransformSemanticUnit::Metadata
    }));

    let major = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "messages": [{"role": "user", "content": [{
                "type":"image_url","image_url":{"url":"https://example.com/private.png"}
            }]}]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect_err("remote Gemini-target media must reject");
    assert_eq!(major.origin, TransformFailureOrigin::TargetCapability);
    assert_eq!(major.semantic_unit, TransformSemanticUnit::ImageUrl);

    let unknown = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "messages": [{"role": "alien", "content": "hello"}]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect_err("unknown OpenAI role must reject");
    assert_eq!(
        unknown.reason_code,
        TransformReasonCode::UnknownSemanticUnit
    );

    let synthesis = transform_request_data(
        &crate::test_transform_context(),
        json!({"contents": [{"parts": [{"text": "hello"}]}]}),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("the materializer-owned OpenAI model placeholder is legal");
    assert!(has_action(&synthesis.summary, TransformAction::Synthesize));
}

#[test]
fn adapter_audit_responses_covers_all_non_stream_outcome_classes() {
    let lossless = transform_request_data(
        &crate::test_transform_context(),
        json!({"model": "gpt-4.1", "input": "hello"}),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("ordinary Responses text must convert");
    assert_eq!(lossless.value["messages"][0]["content"], "hello");

    let minor = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "messages": [{"role": "user", "content": "hello"}],
            "user": "operator-tag"
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .expect("non-semantic metadata may be dropped for Responses");
    assert!(
        minor
            .summary
            .facts
            .iter()
            .any(|fact| { fact.outcome == TransformOutcomeKind::ControlledLossMinor })
    );

    let structured = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "input": "hello",
            "text": {"format": {"type": "json_object"}}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Responses structured output must map to OpenAI");
    assert_eq!(
        structured.value["response_format"],
        json!({"type":"json_object"})
    );

    let unknown = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "input": [{"type": "future_item", "payload": "secret"}]
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("unknown Responses items must reject");
    assert_eq!(
        unknown.reason_code,
        TransformReasonCode::UnknownSemanticUnit
    );

    let synthesis = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "input": [{"role": "user", "content": "hello"}]
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Responses shorthand message IDs may be synthesized");
    assert!(has_reason(
        &synthesis.summary,
        TransformReasonCode::SyntheticCorrelationId
    ));
}

#[test]
fn adapter_audit_anthropic_covers_all_non_stream_outcome_classes() {
    let lossless = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude-sonnet",
            "max_tokens": 64,
            "messages": [{
                "role": "user",
                "content": [{
                    "type": "image",
                    "source": {"type": "base64", "media_type": "image/png", "data": "aGVsbG8="}
                }]
            }]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("Anthropic base64 image must survive as Gemini inlineData");
    assert_eq!(
        lossless.value["contents"][0]["parts"][0]["inlineData"]["data"],
        "aGVsbG8="
    );

    let minor = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude-sonnet",
            "max_tokens": 64,
            "metadata": {"user_id": "opaque"},
            "messages": [{"role": "user", "content": "hello"}]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Anthropic metadata is an explicit minor drop");
    assert!(minor.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.semantic_unit == TransformSemanticUnit::Metadata
    }));

    let rejected_error_state = transform_request_data(&crate::test_transform_context(),
        json!({
            "model": "claude-sonnet",
            "max_tokens": 64,
            "messages": [{
                "role": "user",
                "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "bad", "is_error": true}]
            }]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Responses,
        false,
    )
    .expect_err("Anthropic explicit error control has no equivalent Responses field");
    assert_eq!(
        rejected_error_state.reason_code,
        TransformReasonCode::UnsupportedContent
    );
    assert_eq!(
        rejected_error_state.semantic_unit,
        TransformSemanticUnit::ToolResult
    );
    assert!(
        rejected_error_state
            .summary
            .facts
            .iter()
            .any(|fact| fact.outcome == TransformOutcomeKind::ExplicitReject)
    );

    let unknown = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude-sonnet",
            "max_tokens": 64,
            "messages": [{"role": "system", "content": "hello"}]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("Anthropic has no system message role");
    assert_eq!(
        unknown.reason_code,
        TransformReasonCode::UnknownSemanticUnit
    );

    let synthesis = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4.1",
            "messages": [{"role": "user", "content": "hello"}]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("Anthropic max_tokens has a documented adapter default");
    assert_eq!(synthesis.value["max_tokens"], 4096);
    assert!(synthesis.summary.facts.iter().any(|fact| {
        fact.action == TransformAction::Synthesize
            && fact.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens
            && fact.safe_summary.is_none()
    }));
}

#[test]
fn adapter_audit_gemini_covers_all_non_stream_outcome_classes() {
    let lossless = transform_request_data(
        &crate::test_transform_context(),
        json!({"contents": [{"role": "user", "parts": [{"text": "hello"}]}]}),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("ordinary Gemini text must convert");
    assert_eq!(lossless.value["messages"][0]["content"], "hello");

    let minor = transform_result(
        &crate::test_transform_context(),
        json!({
            "id": "chatcmpl_1",
            "object": "chat.completion",
            "created": 1,
            "model": "gpt-4.1",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "hello"},
                "finish_reason": "stop"
            }]
        }),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Gemini,
    )
    .expect("Gemini response correlation metadata is an explicit minor drop");
    assert!(minor.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.semantic_unit == TransformSemanticUnit::Metadata
    }));

    let major = transform_request_data(&crate::test_transform_context(),
        json!({
            "contents": [{"role": "user", "parts": [{"text": "hello"}]}],
            "safetySettings": [{"category": "HARM_CATEGORY_HATE_SPEECH", "threshold": "BLOCK_LOW_AND_ABOVE"}]
        }),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("Gemini safety policy cannot be silently discarded");
    assert_eq!(major.semantic_unit, TransformSemanticUnit::Metadata);

    let unknown = transform_request_data(
        &crate::test_transform_context(),
        json!({"contents": [{"role": "alien", "parts": [{"text": "hello"}]}]}),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("unknown Gemini role must reject");
    assert_eq!(
        unknown.reason_code,
        TransformReasonCode::UnknownSemanticUnit
    );

    let synthesis = transform_request_data(
        &crate::test_transform_context(),
        json!({"contents": [{"parts": [{"text": "hello"}]}]}),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("missing Gemini role and body model have legal synthesis contracts");
    assert!(has_action(&synthesis.summary, TransformAction::Synthesize));
}

#[test]
fn adapter_audit_rejects_illegal_non_stream_tool_arguments_for_each_source_wire() {
    let cases = [
        (
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            json!({
                "model": "gpt-4.1",
                "messages": [{
                    "role": "assistant",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "lookup", "arguments": "{bad"}
                    }]
                }]
            }),
        ),
        (
            DownstreamProtocol::Responses,
            UpstreamProtocol::Openai,
            json!({
                "model": "gpt-4.1",
                "input": [{
                    "type": "function_call",
                    "call_id": "call_1",
                    "name": "lookup",
                    "arguments": "{bad"
                }]
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Openai,
            json!({
                "model": "claude-sonnet",
                "max_tokens": 64,
                "messages": [{
                    "role": "assistant",
                    "content": [{
                        "type": "tool_use",
                        "id": "toolu_1",
                        "name": "lookup",
                        "input": "not-an-object"
                    }]
                }]
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Openai,
            json!({
                "contents": [{
                    "role": "model",
                    "parts": [{
                        "functionCall": {"name": "lookup", "args": "not-an-object"}
                    }]
                }]
            }),
        ),
    ];

    for (protocol, target, body) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            body,
            protocol,
            target,
            false,
        )
        .expect_err("illegal complete tool arguments must never default to an empty object");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolCall);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
    }
}

#[test]
fn adapter_audit_keeps_reasoning_in_openai_reasoning_content_without_signature() {
    let transformed = transform_result(
        &crate::test_transform_context(),
        json!({
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "thinking", "thinking": "private", "signature": "sig"}],
            "model": "claude-sonnet",
            "stop_reason": "end_turn",
            "stop_sequence": null,
            "usage": {"input_tokens": 1, "output_tokens": 1}
        }),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Openai,
    )
    .expect("Anthropic reasoning should use OpenAI reasoning_content");

    assert_eq!(
        transformed
            .value
            .0
            .pointer("/choices/0/message/reasoning_content"),
        Some(&json!("private"))
    );
    assert!(
        transformed
            .value
            .0
            .pointer("/choices/0/message/content")
            .is_none()
            || transformed.value.0.pointer("/choices/0/message/content") == Some(&Value::Null)
    );
    assert!(!transformed.value.0.to_string().contains("sig"));
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.semantic_unit == TransformSemanticUnit::ReasoningContent
            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.reason_code == TransformReasonCode::UnsupportedReasoning
            && fact.safe_summary.is_none()
    }));
}
