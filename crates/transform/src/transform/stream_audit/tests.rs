use serde_json::json;

use super::*;
use crate::transform::diagnostics::capture_transform_diagnostics;
use crate::transform::stream::StreamTransformer;

fn validate(protocol: UpstreamProtocol, value: Value) -> Result<(), SourceStreamSemanticError> {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        protocol,
        DownstreamProtocol::Openai,
    );
    validate_upstream_stream_frame(
        protocol,
        &value.to_string(),
        &mut transformer.stream_context(),
    )
}

#[test]
fn gemini_stream_tool_calls_require_a_stable_correlation_seed() {
    let without_seed = validate(
        UpstreamProtocol::Gemini,
        json!({
            "candidates":[{"index":0,"content":{"role":"model","parts":[{
                "functionCall":{"name":"weather","args":{"city":"Paris"}},
                "thoughtSignature":"private-signature"
            }]}}]
        }),
    )
    .expect_err("legacy tool call without an id or responseId must reject");
    assert_eq!(
        without_seed.reason_code,
        TransformReasonCode::ToolCorrelationSeedRequired
    );

    validate(
        UpstreamProtocol::Gemini,
        json!({
            "responseId":"gemini-response-1",
            "candidates":[{"index":0,"content":{"role":"model","parts":[{
                "functionCall":{"name":"weather","args":{"city":"Paris"}},
                "thoughtSignature":"private-signature"
            }]}}]
        }),
    )
    .expect("responseId is a stable legacy tool-call correlation seed");
}

#[test]
fn source_stream_audit_allows_unknown_openai_extension_fields() {
    validate(
        UpstreamProtocol::Openai,
        json!({
            "id":"c",
            "object":"chat.completion.chunk",
            "created":1,
            "model":"m",
            "future_root_extension":{"opaque":true},
            "choices":[{
                "index":0,
                "delta":{"audio":{"id":"a"}},
                "finish_reason":null,
                "future_choice_extension":1
            }]
        }),
    )
    .expect("unknown OpenAI extension fields must not close the response schema");
}

#[test]
fn source_stream_audit_rejects_unknown_discriminators_for_closed_wire_semantics() {
    let cases = [
        (
            UpstreamProtocol::Responses,
            json!({"type":"response.future.delta"}),
        ),
        (UpstreamProtocol::Anthropic, json!({"type":"future_event"})),
        (
            UpstreamProtocol::Gemini,
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"futurePart":{}}]}}]}),
        ),
    ];
    for (protocol, value) in cases {
        assert_eq!(
            validate(protocol, value)
                .expect_err("unknown stream semantic must reject")
                .reason_code,
            TransformReasonCode::UnknownSemanticUnit
        );
    }
}

#[test]
fn source_stream_audit_classifies_legal_synthesis_without_public_diagnostics() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Gemini,
        DownstreamProtocol::Responses,
    );
    let (_, summary) = capture_transform_diagnostics(|| {
        validate_upstream_stream_frame(
            UpstreamProtocol::Gemini,
            &json!({
                "candidates":[{"content":{"role":"model","parts":[{"text":"ok"}]}}]
            })
            .to_string(),
            &mut transformer.stream_context(),
        )
    });
    assert!(
        summary
            .action_counts
            .contains_key(&TransformAction::Synthesize)
    );
    assert!(
        summary
            .facts
            .iter()
            .all(|fact| fact.phase == TransformPhase::StreamDecode)
    );
}

#[test]
fn source_stream_audit_rejects_invalid_lifecycle_for_all_wire_families() {
    let mut openai = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Responses,
    );
    validate_upstream_stream_frame(
        UpstreamProtocol::Openai,
        &json!({
            "id":"c",
            "object":"chat.completion.chunk",
            "created":1,
            "model":"m",
            "choices":[{
                "index":0,
                "delta":{"tool_calls":[{
                    "index":0,
                    "id":"call_1",
                    "type":"function",
                    "function":{"name":"lookup","arguments":"{\"city\":"}
                }]},
                "finish_reason":null
            }]
        })
        .to_string(),
        &mut openai.stream_context(),
    )
    .expect("partial OpenAI tool arguments remain valid until terminal correlation");
    let openai_error = validate_upstream_stream_frame(
        UpstreamProtocol::Openai,
        &json!({
            "id":"c",
            "object":"chat.completion.chunk",
            "created":1,
            "model":"m",
            "choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]
        })
        .to_string(),
        &mut openai.stream_context(),
    )
    .expect_err("terminal OpenAI tool arguments must form a JSON object");
    assert_eq!(
        openai_error.semantic_unit,
        TransformSemanticUnit::ToolCallDelta
    );

    let cases = [
        (
            UpstreamProtocol::Responses,
            json!({
                "type":"response.output_text.delta",
                "item_id":"msg_1",
                "output_index":0,
                "content_index":0,
                "delta":"orphan"
            }),
            TransformSemanticUnit::Lifecycle,
        ),
        (
            UpstreamProtocol::Anthropic,
            json!({
                "type":"content_block_delta",
                "index":0,
                "delta":{"type":"text_delta","text":"orphan"}
            }),
            TransformSemanticUnit::Lifecycle,
        ),
        (
            UpstreamProtocol::Gemini,
            json!({
                "candidates":[
                    {"index":0,"content":{"role":"model","parts":[{"text":"a"}]}},
                    {"index":0,"content":{"role":"model","parts":[{"text":"b"}]}}
                ]
            }),
            TransformSemanticUnit::Lifecycle,
        ),
    ];
    for (protocol, value, semantic_unit) in cases {
        let error = validate(protocol, value)
            .expect_err("invalid source lifecycle must reject before DTO conversion");
        assert_eq!(error.reason_code, TransformReasonCode::InvalidProtocolShape);
        assert_eq!(error.semantic_unit, semantic_unit);
    }
}

#[test]
fn target_stream_audit_accepts_openai_reasoning_channel() {
    let mut transformer = StreamTransformer::new(
        &crate::test_transform_context(),
        UpstreamProtocol::Responses,
        DownstreamProtocol::Openai,
    );
    let (_, summary) = capture_transform_diagnostics(|| {
        audit_target_stream_events(
            DownstreamProtocol::Openai,
            &[UnifiedStreamEvent::ReasoningDelta {
                index: 0,
                item_index: None,
                item_id: None,
                part_index: None,
                text: "hidden".to_string(),
            }],
            &mut transformer.stream_context(),
        )
    });
    assert!(
        !summary
            .outcome_counts
            .contains_key(&TransformOutcomeKind::ControlledLossMinor)
    );
    assert!(!summary.action_counts.contains_key(&TransformAction::Drop));
    assert!(!summary.action_counts.contains_key(&TransformAction::Reject));
}
