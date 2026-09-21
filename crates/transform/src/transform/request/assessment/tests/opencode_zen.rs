//! R10.7 OpenCode Zen conversation rules.
//!
//! Zen reuses the gateway's four codecs unchanged. These cases fix the
//! platform-owned boundaries: no routing/provider control, no hosted tools, no
//! remote conversation state, no model-brand policy, and no local model
//! allowlist. Every case is a pure assessment with no network or database.

use super::*;

fn zen(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::OpencodeZen,
        api_id,
    }
}

const ZEN_APIS: [ChannelApiId; 4] = [
    ChannelApiId::ChatCompletions,
    ChannelApiId::Responses,
    ChannelApiId::Messages,
    ChannelApiId::GenerateContent,
];

fn source_for(api_id: ChannelApiId) -> DownstreamProtocol {
    match api_id {
        ChannelApiId::Responses => DownstreamProtocol::Responses,
        ChannelApiId::Messages => DownstreamProtocol::Anthropic,
        ChannelApiId::GenerateContent => DownstreamProtocol::Gemini,
        _ => DownstreamProtocol::Openai,
    }
}

#[test]
fn zen_declared_controls_are_refused_before_normalization_and_after_patch() {
    let source_cases: Vec<(&str, Value)> = vec![
        ("provider", json!({"only": ["example-provider"]})),
        ("models", json!(["example-vendor/other-model"])),
        (
            "fallbacks",
            json!([{"model": "example-vendor/other-model"}]),
        ),
        ("route", json!("fallback")),
        ("preset", json!("example-preset")),
        ("presets", json!(["example-preset"])),
        ("plugins", json!([{"id": "web"}])),
        ("web_search_options", json!({})),
        ("tools", json!([{"type": "image_generation"}])),
        ("tools", json!([{"type": "openai:web_search"}])),
    ];
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let source = source_for(api_id);
        for (field, value) in &source_cases {
            let mut payload = text_request(source);
            // An Anthropic-shaped tool list carries no `type`, so the hosted
            // tool case is only expressible on the OpenAI and Responses wires.
            if *field == "tools" && source == DownstreamProtocol::Anthropic {
                continue;
            }
            payload[field] = value.clone();
            let failure = assess(payload, source, zen(api_id), false)
                .expect_err("a control Zen does not declare must be refused");
            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
            assert_eq!(failure.phase, TransformPhase::RequestEncode);
        }
        // The same control introduced by Patch is refused on the final request.
        let proof = assess(text_request(source), source, zen(api_id), false)
            .unwrap()
            .value;
        for (field, value) in &source_cases {
            if *field == "tools" && source == DownstreamProtocol::Anthropic {
                continue;
            }
            let mut patched = proof.payload().clone();
            patched[field] = value.clone();
            assert!(
                proof.validate_after_patch(&patched).is_err(),
                "{api_id:?}/{field} must not be introduced by Patch"
            );
        }
    }
}

#[test]
fn zen_gemini_refuses_hosted_tool_keys_before_normalization_and_after_patch() {
    for key in [
        "googleSearch",
        "codeExecution",
        "urlContext",
        "googleSearchRetrieval",
        "futureHostedTool",
    ] {
        let mut payload = text_request(DownstreamProtocol::Gemini);
        payload["tools"] = json!([{(key): {}}]);
        let failure = assess(
            payload,
            DownstreamProtocol::Gemini,
            zen(ChannelApiId::GenerateContent),
            false,
        )
        .expect_err("Zen's Gemini entry does not expose hosted tools");
        assert_eq!(
            failure.origin,
            TransformFailureOrigin::TargetCapability,
            "{key}"
        );

        let proof = assess(
            text_request(DownstreamProtocol::Gemini),
            DownstreamProtocol::Gemini,
            zen(ChannelApiId::GenerateContent),
            false,
        )
        .unwrap()
        .value;
        let mut patched = proof.payload().clone();
        patched["tools"] = json!([{(key): {}}]);
        assert!(
            proof.validate_after_patch(&patched).is_err(),
            "Patch must not introduce {key}"
        );
    }

    let mut payload = text_request(DownstreamProtocol::Gemini);
    payload["tools"] = json!([{
        "functionDeclarations": [{
            "name": "lookup",
            "parameters": {"type": "OBJECT", "properties": {}}
        }]
    }]);
    assess(
        payload,
        DownstreamProtocol::Gemini,
        zen(ChannelApiId::GenerateContent),
        false,
    )
    .expect("ordinary Gemini function declarations remain supported");

    let mut mixed = text_request(DownstreamProtocol::Gemini);
    mixed["tools"] = json!([{
        "functionDeclarations": [{"name": "lookup", "parameters": {"type": "OBJECT"}}],
        "futureHostedTool": {}
    }]);
    assert!(
        assess(
            mixed,
            DownstreamProtocol::Gemini,
            zen(ChannelApiId::GenerateContent),
            false,
        )
        .is_err(),
        "a hosted carrier cannot hide beside ordinary functions"
    );
}

#[test]
fn zen_business_json_reusing_control_names_is_never_recursively_refused() {
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["tools"] = json!([{
        "type": "function",
        "function": {
            "name": "echo",
            "parameters": {
                "type": "object",
                "properties": {
                    "provider": {"type": "object"},
                    "models": {"type": "array"},
                    "plugins": {"type": "array"},
                    "presets": {"type": "array"}
                }
            }
        }
    }]);
    payload["messages"] = json!([
        {"role": "user", "content": "hello"},
        {
            "role": "assistant",
            "content": null,
            "tool_calls": [{
                "id": "call_zen_1",
                "type": "function",
                "function": {
                    "name": "echo",
                    "arguments": "{\"provider\":{\"only\":[]},\"models\":[\"x\"],\"plugins\":[]}"
                }
            }]
        },
        {"role": "tool", "tool_call_id": "call_zen_1", "content": "{\"presets\":[]}"}
    ]);
    let proof = assess(
        payload,
        DownstreamProtocol::Openai,
        zen(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap()
    .value;
    assert!(
        proof.payload().get("provider").is_none(),
        "Zen never gains a routing control"
    );
    assert_eq!(
        proof.payload()["tools"][0]["function"]["parameters"]["properties"]["provider"],
        json!({"type": "object"})
    );
    assert_eq!(
        proof.payload()["messages"][1]["tool_calls"][0]["function"]["arguments"],
        json!("{\"provider\":{\"only\":[]},\"models\":[\"x\"],\"plugins\":[]}")
    );
    proof.validate_after_patch(proof.payload()).unwrap();
}

#[test]
fn zen_has_no_local_model_allowlist_or_brand_policy() {
    // An arbitrary concrete model slug is accepted on every declared entry and
    // is frozen verbatim into the upstream request.
    for api_id in ZEN_APIS {
        let source = source_for(api_id);
        for model in [
            "future-vendor/unknown-model-v9",
            "deepseek-reasoner",
            "claude-sonnet-4",
            "gemini-2.5-pro",
            "opencode-zen-internal/whatever",
        ] {
            let target = zen(api_id);
            let proof = assess_generation_request(
                &crate::test_transform_context(),
                text_request(source),
                source,
                target,
                model,
                false,
                ChannelRequestPolicy::default(),
            )
            .unwrap_or_else(|failure| panic!("{api_id:?}/{model} must not be blocked: {failure:?}"))
            .value;
            if api_id == ChannelApiId::GenerateContent {
                // The Gemini wire carries the frozen model in the URL terminal
                // segment and the body has no `model` field.
                assert!(proof.payload().get("model").is_none());
                assert!(proof.payload().get("contents").is_some());
            } else {
                assert_eq!(proof.payload()["model"], model);
            }
        }
    }
    // A DeepSeek-brand model name must not import DeepSeek's own Chat rules:
    // DeepSeek refuses an unsupported JSON-Schema dialect on its Chat entry,
    // while Zen serves the same body through the shared codec.
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["response_format"] = json!({
        "type": "json_schema",
        "json_schema": {
            "name": "vendor",
            "strict": true,
            "schema": {"type": "object", "properties": {"value": {"type": "string", "format": "uuid"}}}
        }
    });
    let zen_target = zen(ChannelApiId::ChatCompletions);
    let deepseek_target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let zen_proof = assess_generation_request(
        &crate::test_transform_context(),
        payload.clone(),
        DownstreamProtocol::Openai,
        zen_target,
        "deepseek-reasoner",
        false,
        ChannelRequestPolicy::default(),
    );
    let deepseek_proof = assess_generation_request(
        &crate::test_transform_context(),
        payload,
        DownstreamProtocol::Openai,
        deepseek_target,
        "deepseek-reasoner",
        false,
        ChannelRequestPolicy::default(),
    );
    assert!(
        zen_proof.is_ok(),
        "Zen must not inherit DeepSeek's Chat restrictions from a model name"
    );
    assert!(
        deepseek_proof.is_err(),
        "the DeepSeek channel keeps its own already-declared restriction"
    );
    assert_eq!(
        zen_proof.unwrap().value.payload()["response_format"]["json_schema"]["strict"],
        true,
        "Zen serves the same portable body through the shared codec"
    );
}

#[test]
fn zen_refuses_remote_conversation_state_on_every_entry() {
    for (api_id, source, field, value) in [
        (
            ChannelApiId::Responses,
            DownstreamProtocol::Responses,
            "store",
            json!(true),
        ),
        (
            ChannelApiId::Responses,
            DownstreamProtocol::Responses,
            "previous_response_id",
            json!("resp_previous"),
        ),
        (
            ChannelApiId::ChatCompletions,
            DownstreamProtocol::Openai,
            "store",
            json!(true),
        ),
        (
            ChannelApiId::ChatCompletions,
            DownstreamProtocol::Openai,
            "conversation",
            json!("conv_previous"),
        ),
        (
            ChannelApiId::ChatCompletions,
            DownstreamProtocol::Openai,
            "background",
            json!(true),
        ),
        (
            ChannelApiId::Messages,
            DownstreamProtocol::Anthropic,
            "previous_response_id",
            json!("resp_previous"),
        ),
    ] {
        let mut payload = text_request(source);
        payload[field] = value;
        let failure = assess(payload, source, zen(api_id), false)
            .expect_err("no Zen entry keeps remote conversation state");
        assert!(
            matches!(
                failure.origin,
                TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability
            ),
            "{api_id:?}/{field}: {failure:?}"
        );
    }
    // The Responses entry still materializes an explicit stateless target.
    let proof = assess(
        text_request(DownstreamProtocol::Responses),
        DownstreamProtocol::Responses,
        zen(ChannelApiId::Responses),
        false,
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["store"], Value::Bool(false));
}

#[test]
fn zen_model_and_stream_stay_gateway_owned_for_every_entry() {
    for api_id in ZEN_APIS {
        let source = source_for(api_id);
        for stream in [false, true] {
            let proof = assess(text_request(source), source, zen(api_id), stream)
                .unwrap()
                .value;
            if api_id == ChannelApiId::GenerateContent {
                // The Gemini wire carries both the frozen model and the stream
                // mode in the URL terminal segment and action, never in the
                // body; the adapter test owns those exact URLs.
                assert!(proof.payload().get("model").is_none());
                assert!(proof.payload().get("stream").is_none());
                let mut patched = proof.payload().clone();
                patched["model"] = json!("other-model");
                assert!(
                    proof.validate_after_patch(&patched).is_err(),
                    "{api_id:?}/model must stay frozen"
                );
                continue;
            }
            assert_eq!(proof.payload()["model"], "upstream-model");
            match proof.payload().get("stream") {
                Some(value) => assert_eq!(value, &Value::Bool(stream), "{api_id:?}"),
                None => assert!(!stream, "{api_id:?} must materialize a true stream"),
            }
            for (field, value) in [("model", json!("other-model")), ("stream", json!(!stream))] {
                let mut patched = proof.payload().clone();
                patched[field] = value;
                assert!(
                    proof.validate_after_patch(&patched).is_err(),
                    "{api_id:?}/{field} must stay frozen"
                );
            }
        }
    }
}

#[test]
fn zen_native_reasoning_and_tool_carriers_survive_without_forging() {
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["messages"] = json!([
        {"role": "user", "content": "hello"},
        {
            "role": "assistant",
            "content": null,
            "reasoning": "plan",
            "reasoning_details": [{"type": "reasoning.encrypted", "data": "b3BhcXVl"}],
            "tool_calls": [{
                "id": "call_zen_reasoning",
                "type": "function",
                "function": {"name": "echo", "arguments": "{\"a\":1}"}
            }]
        },
        {"role": "tool", "tool_call_id": "call_zen_reasoning", "content": "{\"ok\":true}"},
        {"role": "user", "content": "continue"}
    ]);
    let proof = assess(
        payload,
        DownstreamProtocol::Openai,
        zen(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["messages"][1]["reasoning"], "plan");
    assert_eq!(
        proof.payload()["messages"][1]["reasoning_details"][0]["type"],
        "reasoning.encrypted"
    );
    assert_eq!(
        proof.payload()["messages"][1]["reasoning_details"][0]["data"],
        "b3BhcXVl"
    );
    assert_eq!(
        proof.payload()["messages"][1]["tool_calls"][0]["id"],
        "call_zen_reasoning"
    );
    assert_eq!(
        proof.payload()["messages"][2]["tool_call_id"],
        "call_zen_reasoning"
    );
    proof.validate_after_patch(proof.payload()).unwrap();

    // A cross-wire vendor signature has no declared Zen equivalent and is
    // refused instead of being forged into an Anthropic signature.
    let payload = json!({
        "model": "public-model",
        "max_tokens": 8,
        "messages": [
            {"role": "user", "content": "hello"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "plan", "signature": "vendor-signature"}
            ]}
        ]
    });
    assert!(
        assess(
            payload,
            DownstreamProtocol::Anthropic,
            zen(ChannelApiId::ChatCompletions),
            false
        )
        .is_err(),
        "an unmapped vendor signature must not be forged into another wire"
    );
}

#[test]
fn another_channel_never_inherits_the_zen_rules() {
    // The same payload Zen refuses stays legal for a compatibility channel that
    // genuinely declares those extensions.
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["provider"] = json!({"only": ["example-provider"]});
    let compatible = ChannelApiIdentity {
        channel_type: ChannelType::OpenaiCompatible,
        api_id: ChannelApiId::ChatCompletions,
    };
    assess(
        payload.clone(),
        DownstreamProtocol::Openai,
        compatible,
        false,
    )
    .expect("a compatibility channel keeps its own opaque-extension policy");
    assert!(
        assess(
            payload,
            DownstreamProtocol::Openai,
            zen(ChannelApiId::ChatCompletions),
            false
        )
        .is_err()
    );
    // OpenRouter keeps its own `provider` support, so the rule sets never blur.
    let openrouter = ChannelApiIdentity {
        channel_type: ChannelType::Openrouter,
        api_id: ChannelApiId::ChatCompletions,
    };
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["provider"] = json!({"only": ["example-provider"]});
    assess(payload, DownstreamProtocol::Openai, openrouter, false)
        .expect("OpenRouter declares and keeps the provider routing control");
}
