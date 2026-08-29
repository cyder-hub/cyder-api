use super::*;

#[test]
fn test_transform_request_data_responses_to_openai_with_function_call_output() {
    let responses_request = json!({
        "model": "deepseek-ai/DeepSeek-V3.2",
        "input": [
            {"role": "user", "content": "Search for BoardMix"},
            {"role": "assistant", "content": "I will search for BoardMix.\n\n"},
            {
                "type": "function_call",
                "call_id": "call_123",
                "name": "search_web",
                "arguments": ""
            },
            {
                "type": "function_call_output",
                "call_id": "call_123",
                "output": "{\"error\":\"query is required\"}"
            }
        ],
        "stream": true
    });

    let transformed = transform_request_data(
        &crate::test_transform_context(),
        responses_request,
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        true,
    )
    .expect("Responses to OpenAI request transform must succeed")
    .value;

    assert!(transformed.get("input").is_none());
    assert_eq!(transformed["messages"][0]["role"], json!("user"));
    assert_eq!(
        transformed["messages"][0]["content"],
        json!("Search for BoardMix")
    );
    assert_eq!(transformed["messages"][2]["role"], json!("assistant"));
    assert_eq!(
        transformed["messages"][2]["tool_calls"][0]["id"],
        json!("call_123")
    );
    assert_eq!(
        transformed["messages"][2]["tool_calls"][0]["function"]["name"],
        json!("search_web")
    );
    assert_eq!(transformed["messages"][3]["role"], json!("tool"));
    assert_eq!(
        transformed["messages"][3]["tool_call_id"],
        json!("call_123")
    );
    assert_eq!(
        transformed["messages"][3]["content"],
        json!("{\"error\":\"query is required\"}")
    );
}

#[test]
fn responses_reasoning_effort_maps_to_openai_and_summary_is_safely_ignored() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "input": "hello",
            "reasoning": {"effort": "medium", "summary": "detailed"}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Responses qualitative reasoning must map to OpenAI");

    assert_eq!(transformed.value["reasoning_effort"], json!("medium"));
    assert!(transformed.value.get("reasoning").is_none());
    assert_eq!(transformed.value["messages"][0]["content"], json!("hello"));
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.semantic_unit == TransformSemanticUnit::ReasoningContent
            && fact.reason_code == TransformReasonCode::UnsupportedReasoning
    }));
}

#[test]
fn anthropic_qualitative_reasoning_maps_to_openai_without_injecting_cot() {
    for (thinking, output_config, expected) in [
        (
            json!({"type": "adaptive", "display": "summarized"}),
            json!({"effort": "medium"}),
            "medium",
        ),
        (json!({"type": "adaptive"}), json!(null), "high"),
        (json!({"type": "disabled"}), json!(null), "none"),
        (
            json!({"type": "adaptive"}),
            json!({"effort": "max"}),
            "xhigh",
        ),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "model": "claude",
                "messages": [{"role": "user", "content": "hello"}],
                "max_tokens": 64,
                "thinking": thinking,
                "output_config": output_config
            }),
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Openai,
            false,
        )
        .expect("Anthropic qualitative reasoning must map to OpenAI");

        assert_eq!(transformed.value["reasoning_effort"], json!(expected));
        assert_eq!(transformed.value["messages"][0]["content"], json!("hello"));
    }

    let display = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 64,
            "thinking": {"type": "adaptive", "display": "omitted"}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("display preference must be safely ignored");
    assert!(display.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.reason_code == TransformReasonCode::UnsupportedReasoning
    }));

    let max = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 64,
            "thinking": {"type": "adaptive"},
            "output_config": {"effort": "max"}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("max effort must use the closest OpenAI effort");
    assert!(max.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Synthesize
            && fact.reason_code == TransformReasonCode::UnsupportedReasoning
    }));
}

#[test]
fn anthropic_enabled_thinking_budget_maps_to_openai_with_audited_loss() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 4096,
            "thinking": {"type": "enabled", "budget_tokens": 1024}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Anthropic numeric thinking budget must degrade to OpenAI effort");

    assert_eq!(transformed.value["reasoning_effort"], json!("high"));
    assert_eq!(transformed.value["max_tokens"], json!(4096));
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Synthesize
            && fact.semantic_unit == TransformSemanticUnit::ReasoningContent
            && fact.reason_code == TransformReasonCode::UnsupportedReasoning
    }));
}

#[test]
fn gemini_reasoning_controls_map_to_openai_with_budget_sentinels() {
    for (thinking_config, expected) in [
        (
            json!({"thinkingLevel": "low", "includeThoughts": true}),
            Some("low"),
        ),
        (json!({"thinkingBudget": 0}), Some("none")),
    ] {
        let expects_include_thoughts_loss =
            thinking_config.get("includeThoughts") == Some(&json!(true));
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "contents": [{"role": "user", "parts": [{"text": "hello"}]}],
                "generationConfig": {"thinkingConfig": thinking_config}
            }),
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Openai,
            false,
        )
        .expect("Gemini reasoning control must map to OpenAI");

        assert_eq!(
            transformed
                .value
                .get("reasoning_effort")
                .and_then(serde_json::Value::as_str),
            expected
        );
        assert_eq!(transformed.value["messages"][0]["content"], json!("hello"));
        if expects_include_thoughts_loss {
            assert!(transformed.summary.facts.iter().any(|fact| {
                fact.outcome == TransformOutcomeKind::ControlledLossMinor
                    && fact.action == TransformAction::Drop
                    && fact.reason_code == TransformReasonCode::UnsupportedReasoning
            }));
        }
    }
}

#[test]
fn responses_multimodal_input_maps_to_openai_image_audio_and_file_parts() {
    let transformed = transform_request_data(&crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "input": [{
                "type": "message",
                "role": "user",
                "content": [
                    {"type": "input_image", "image_url": "https://example.com/image.png", "detail": "high"},
                    {"type": "input_image", "image_url": "data:image/png;base64,ZmFrZQ==", "detail": "auto"},
                    {"type": "input_audio", "input_audio": {"data": "UklGRg==", "format": "wav"}},
                    {"type": "input_file", "filename": "report.pdf", "file_data": "JVBERi0="},
                    {"type": "input_image", "file_id": "file_123", "detail": "auto"}
                ]
            }]
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("portable Responses multimodal input must map to OpenAI");

    let parts = transformed.value["messages"][0]["content"]
        .as_array()
        .expect("OpenAI multimodal content parts");
    assert_eq!(parts[0]["type"], json!("image_url"));
    assert_eq!(parts[0]["image_url"]["detail"], json!("high"));
    assert_eq!(
        parts[1]["image_url"]["url"],
        json!("data:image/png;base64,ZmFrZQ==")
    );
    assert_eq!(
        parts[2],
        json!({"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}})
    );
    assert_eq!(
        parts[3],
        json!({"type":"file","file":{"file_data":"JVBERi0=","filename":"report.pdf"}})
    );
    assert_eq!(
        parts[4],
        json!({"type":"file","file":{"file_id":"file_123"}})
    );
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Synthesize
            && fact.semantic_unit == TransformSemanticUnit::FileId
    }));
}

#[test]
fn anthropic_multimodal_input_maps_to_openai_without_textualizing_payloads() {
    let transformed = transform_request_data(&crate::test_transform_context(),
        json!({
            "model": "claude",
            "max_tokens": 64,
            "messages": [{
                "role": "user",
                "content": [
                    {
                        "type": "image",
                        "source": {"type": "base64", "media_type": "image/png", "data": "ZmFrZQ=="},
                        "cache_control": {"type": "ephemeral"}
                    },
                    {
                        "type": "image",
                        "source": {"type": "url", "url": "https://example.com/image.webp"}
                    },
                    {
                        "type": "document",
                        "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERi0="},
                        "title": "report.pdf"
                    }
                ]
            }]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("portable Anthropic multimodal input must map to OpenAI");

    let parts = transformed.value["messages"][0]["content"]
        .as_array()
        .expect("OpenAI multimodal content parts");
    assert_eq!(
        parts[0]["image_url"]["url"],
        json!("data:image/png;base64,ZmFrZQ==")
    );
    assert_eq!(
        parts[1]["image_url"]["url"],
        json!("https://example.com/image.webp")
    );
    assert_eq!(
        parts[2],
        json!({"type":"file","file":{"file_data":"JVBERi0=","filename":"report.pdf"}})
    );
    assert!(!transformed.value.to_string().contains("file_data: "));
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.semantic_unit == TransformSemanticUnit::Metadata
    }));
}

#[test]
fn gemini_multimodal_input_classifies_inline_media_for_openai() {
    let transformed = transform_request_data(&crate::test_transform_context(),
        json!({
            "contents": [{
                "role": "user",
                "parts": [
                    {"inlineData": {"mimeType": "image/jpeg", "data": "ZmFrZQ=="}},
                    {"inlineData": {"mimeType": "audio/mpeg", "data": "SUQz", "displayName": "voice.mp3"}},
                    {"inlineData": {"mimeType": "application/pdf", "data": "JVBERi0=", "displayName": "report.pdf"}},
                    {"fileData": {"mimeType": "image/png", "fileUri": "https://example.com/image.png", "displayName": "ignored.png"}}
                ]
            }]
        }),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("portable Gemini multimodal input must map to OpenAI");

    let parts = transformed.value["messages"][0]["content"]
        .as_array()
        .expect("OpenAI multimodal content parts");
    assert_eq!(
        parts[0]["image_url"]["url"],
        json!("data:image/jpeg;base64,ZmFrZQ==")
    );
    assert_eq!(
        parts[1],
        json!({"type":"input_audio","input_audio":{"data":"SUQz","format":"mp3"}})
    );
    assert_eq!(
        parts[2],
        json!({"type":"file","file":{"file_data":"JVBERi0=","filename":"report.pdf"}})
    );
    assert_eq!(
        parts[3]["image_url"]["url"],
        json!("https://example.com/image.png")
    );
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.semantic_unit == TransformSemanticUnit::Metadata
    }));
}

#[test]
fn openai_image_reference_reaches_anthropic_natively_with_detail_loss() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-4",
            "messages": [{
                "role": "user",
                "content": [{
                    "type": "image_url",
                    "image_url": {
                        "url": "https://images.example.com/chart.png",
                        "detail": "high"
                    }
                }]
            }]
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("portable image reference must remain sendable");

    assert_eq!(
        transformed.value["messages"][0]["content"],
        json!([{
            "type":"image",
            "source":{"type":"url","url":"https://images.example.com/chart.png"}
        }])
    );
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Drop
            && fact.reason_code == TransformReasonCode::UnsupportedImageDetail
            && fact.safe_summary.is_none()
    }));
}

#[test]
fn openai_stream_usage_false_is_overridden_with_a_bounded_diagnostic() {
    let data = json!({
        "model": "gemini-2.5-pro",
        "messages": [{"role": "user", "content": "hello"}],
        "stream": true,
        "stream_options": {"include_usage": false},
        "vendor_extension": true
    });

    let transformed = transform_request_data(
        &crate::test_transform_context(),
        data,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Openai,
        true,
    )
    .expect("a valid streaming request must be normalized");

    assert_eq!(
        transformed.value,
        json!({
            "model": "gemini-2.5-pro",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true,
            "stream_options": {"include_usage": true},
            "vendor_extension": true
        })
    );
    assert!(transformed.summary.facts.iter().any(|fact| {
        fact.outcome == TransformOutcomeKind::ControlledLossMinor
            && fact.action == TransformAction::Synthesize
            && fact.semantic_unit == TransformSemanticUnit::Usage
            && fact.reason_code == TransformReasonCode::PolicyOverride
    }));
}

#[test]
fn openai_stream_usage_omission_is_inserted_without_override_diagnostic() {
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true
        }),
        DownstreamProtocol::Openai,
        UpstreamProtocol::Openai,
        true,
    )
    .expect("omitted usage option must be inserted");

    assert_eq!(transformed.value["stream_options"]["include_usage"], true);
    assert!(
        transformed
            .summary
            .facts
            .iter()
            .all(|fact| fact.reason_code != TransformReasonCode::PolicyOverride)
    );
}

#[test]
fn openai_stream_usage_type_errors_are_payload_safe_rejections() {
    for request in [
        json!({
            "model": "gpt",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true,
            "stream_options": "payload-secret-marker"
        }),
        json!({
            "model": "gpt",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true,
            "stream_options": {"include_usage": "payload-secret-marker"}
        }),
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Openai,
            true,
        )
        .expect_err("malformed usage options must be rejected");

        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
        assert_eq!(failure.semantic_unit, TransformSemanticUnit::Usage);
        assert!(!format!("{failure:?}").contains("payload-secret-marker"));
    }
}

#[test]
fn openai_response_target_rejects_cross_wire_audio_and_file_data() {
    for (mime_type, display_name, expected_unit) in [
        ("audio/wav", None, TransformSemanticUnit::AudioData),
        (
            "application/pdf",
            Some("report.pdf"),
            TransformSemanticUnit::FileData,
        ),
    ] {
        let failure = transform_result(
            &crate::test_transform_context(),
            json!({
                "candidates": [{
                    "index": 0,
                    "content": {
                        "role": "model",
                        "parts": [{
                            "inlineData": {
                                "mimeType": mime_type,
                                "data": "AA==",
                                "displayName": display_name
                            }
                        }]
                    },
                    "finishReason": "STOP"
                }]
            }),
            UpstreamProtocol::Gemini,
            DownstreamProtocol::Openai,
        )
        .expect_err("OpenAI response target must reject unencodable media");

        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(failure.phase, TransformPhase::ResponseEncode);
        assert_eq!(failure.semantic_unit, expected_unit);
        assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    }
}

#[test]
fn portable_tool_controls_from_each_cross_wire_protocol_reach_openai() {
    let responses = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "gpt-5",
            "input": "weather",
            "tools": [{
                "type": "function",
                "name": "weather",
                "description": "lookup",
                "parameters": {"type": "object", "properties": {"city": {"type": "string"}}},
                "strict": true
            }],
            "tool_choice": {
                "type": "allowed_tools",
                "mode": "required",
                "tools": [{"type": "function", "name": "weather"}]
            },
            "parallel_tool_calls": false
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Responses portable tools must transform")
    .value;
    assert_eq!(responses["tools"][0]["function"]["strict"], true);
    assert_eq!(responses["tool_choice"]["type"], "allowed_tools");
    assert_eq!(
        responses["tool_choice"]["allowed_tools"]["mode"],
        "required"
    );
    assert_eq!(responses["parallel_tool_calls"], false);

    let anthropic = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude-sonnet",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "weather"}],
            "tools": [{
                "name": "weather",
                "description": "lookup",
                "input_schema": {"type": "object"},
                "strict": true
            }],
            "tool_choice": {
                "type": "tool",
                "name": "weather",
                "disable_parallel_tool_use": true
            }
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Anthropic portable tools must transform")
    .value;
    assert_eq!(anthropic["tools"][0]["function"]["strict"], true);
    assert_eq!(anthropic["tool_choice"]["function"]["name"], "weather");
    assert_eq!(anthropic["parallel_tool_calls"], false);

    let gemini = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "contents": [{"role": "user", "parts": [{"text": "weather"}]}],
            "tools": [{"functionDeclarations": [{
                "name": "weather",
                "description": "lookup",
                "parameters": {"type": "object"}
            }]}],
            "toolConfig": {"functionCallingConfig": {
                "mode": "VALIDATED",
                "allowedFunctionNames": ["weather"]
            }}
        }),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect("Gemini portable tools must transform")
    .value;
    assert_eq!(gemini["tools"][0]["function"]["strict"], true);
    assert_eq!(gemini["tool_choice"]["type"], "allowed_tools");
    assert_eq!(gemini["tool_choice"]["allowed_tools"]["mode"], "auto");
    assert_eq!(
        gemini["tool_choice"]["allowed_tools"]["tools"][0]["function"]["name"],
        "weather"
    );
}
