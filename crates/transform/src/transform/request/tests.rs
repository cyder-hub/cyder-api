use super::*;
use serde_json::json;

#[test]
fn same_contract_open_envelope_extensions_are_preserved_for_all_four_codecs() {
    for (source, target, mut payload) in [
        (
            DownstreamProtocol::Openai,
            UpstreamProtocol::Openai,
            json!({"model":"model","messages":[{"role":"user","content":"hi"}]}),
        ),
        (
            DownstreamProtocol::Responses,
            UpstreamProtocol::Responses,
            json!({"model":"model","input":"hi","store":false}),
        ),
        (
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Anthropic,
            json!({"model":"model","messages":[{"role":"user","content":"hi"}],"max_tokens":1}),
        ),
        (
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Gemini,
            json!({"contents":[{"parts":[{"text":"hi"}]}]}),
        ),
    ] {
        payload["vendor_request_extension"] = json!({"opaque":[1,2,3]});
        let original = payload.clone();
        let result = transform_request_data(
            &crate::test_transform_context(),
            payload,
            source,
            target,
            false,
        )
        .unwrap();
        assert_eq!(
            result.value, original,
            "{source:?} same contract extensions must remain raw"
        );
    }
}

#[test]
fn business_schema_properties_are_not_protocol_envelope_controls_across_contracts() {
    let schema = json!({"type":"object","properties":{
        "vendor_request_extension":{"type":"string"},
        "generationConfig":{"properties":{"thinking_config":{"const":"opaque"}}},
        "logit_bias":{"type":"object"},
        "temperature":{"const":900}
    }});
    let payload = json!({"model":"model", "messages":[{"role":"user","content":"hi"}],
        "tools":[{"type":"function","function":{"name":"lookup","parameters":schema,"strict":false}}]});
    let result = transform_request_data(
        &crate::test_transform_context(),
        payload,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        false,
    )
    .unwrap();
    assert_eq!(result.value["tools"][0]["parameters"], schema);
}

#[test]
fn cross_contract_gemini_safety_settings_are_not_silently_discarded() {
    let payload = json!({"contents":[{"parts":[{"text":"hi"}]}],
        "safetySettings":[{"category":"HARM_CATEGORY_HATE_SPEECH","threshold":"BLOCK_NONE"}]});
    let preserved = transform_request_data(
        &crate::test_transform_context(),
        payload.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        false,
    )
    .unwrap();
    assert_eq!(preserved.value, payload);
    let failure = transform_request_data(
        &crate::test_transform_context(),
        payload,
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("no cross-contract safety policy mapping is declared");
    assert_eq!(failure.reason_code, TransformReasonCode::UnsupportedContent);
    assert_eq!(failure.semantic_unit, TransformSemanticUnit::Metadata);
}

#[test]
fn final_generation_validation_rejects_unknown_utility_and_mismatched_channel_apis() {
    let payload = json!({"model":"model", "messages":[{"role":"user","content":"hi"}]});
    for api in [
        ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::ChatCompletions,
        },
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Embeddings,
        },
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        },
        ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        },
    ] {
        let error = validate_final_generation_request(&payload, UpstreamProtocol::Openai, &api)
            .expect_err("the API identity must match its declared generation contract");
        assert_eq!(error.path, "$");
    }
}

#[test]
fn final_channel_parameter_validation_checks_controls_without_touching_business_schema() {
    let api = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let original = json!({
        "model":"model", "messages":[{"role":"user","content":"hi"}],
        "temperature":2, "top_p":1, "max_tokens":1,
        "tools":[{"type":"function", "function":{
            "name":"lookup", "parameters":{"type":"object","properties":{
                "temperature":{"const":900}, "logit_bias":{"type":"object"},
                "google":{"properties":{"thinking_config":{"const":"opaque"}}}
            }}
        }}]
    });
    assert!(validate_final_generation_request(&original, UpstreamProtocol::Openai, &api).is_ok());
    for (field, value, path) in [
        ("temperature", json!(2.01), "/temperature"),
        ("top_p", json!(-0.01), "/top_p"),
        ("max_tokens", json!(0), "/max_tokens"),
        ("n", json!(1.5), "/n"),
    ] {
        let mut payload = original.clone();
        payload[field] = value;
        let error = validate_final_generation_request(&payload, UpstreamProtocol::Openai, &api)
            .expect_err("invalid explicit controls must not be clamped or defaulted");
        assert_eq!(error.path, path);
        assert_eq!(payload["tools"], original["tools"]);
    }
}

#[test]
fn final_generation_validation_accepts_each_upstream_wire_and_unknown_extensions() {
    for (protocol, payload) in [
        (
            UpstreamProtocol::Openai,
            json!({
                "model": "gpt",
                "messages": [{"role": "user", "content": "hi"}],
                "vendor_extension": {"enabled": true}
            }),
        ),
        (
            UpstreamProtocol::Responses,
            json!({"model": "gpt", "input": "hi", "store": false}),
        ),
        (
            UpstreamProtocol::Anthropic,
            json!({
                "model": "claude",
                "messages": [{"role": "user", "content": "hi"}],
                "max_tokens": 1
            }),
        ),
        (
            UpstreamProtocol::Gemini,
            json!({
                "contents": [{"parts": [{"text": "hi"}]}],
                "generationConfig":{"candidateCount":1}
            }),
        ),
    ] {
        assert!(
            validate_final_generation_request(
                &payload,
                protocol,
                &match protocol {
                    UpstreamProtocol::Openai => ChannelApiIdentity {
                        channel_type: ChannelType::Openai,
                        api_id: ChannelApiId::ChatCompletions
                    },
                    UpstreamProtocol::Responses => ChannelApiIdentity {
                        channel_type: ChannelType::Openai,
                        api_id: ChannelApiId::Responses
                    },
                    UpstreamProtocol::Anthropic => ChannelApiIdentity {
                        channel_type: ChannelType::Anthropic,
                        api_id: ChannelApiId::Messages
                    },
                    UpstreamProtocol::Gemini => ChannelApiIdentity {
                        channel_type: ChannelType::Gemini,
                        api_id: ChannelApiId::GenerateContent
                    },
                },
            )
            .is_ok(),
            "{protocol:?}"
        );
    }
}

#[test]
fn final_generation_validation_reports_safe_field_paths() {
    let invalid = json!({
        "model": "gpt",
        "messages": "replaced-by-patch"
    });
    let error = validate_final_generation_request(
        &invalid,
        UpstreamProtocol::Openai,
        &ChannelApiIdentity {
            channel_type: ChannelType::OpenaiCompatible,
            api_id: ChannelApiId::ChatCompletions,
        },
    )
    .expect_err("invalid patched messages must be rejected");
    assert_eq!(error.path, "/messages");
    assert_eq!(error.reason, "must be an array");
    assert!(!error.to_string().contains("replaced-by-patch"));
}

#[test]
fn final_responses_validation_rejects_stateful_or_unfinalized_targets() {
    for (field, value, expected_path) in [
        ("store", json!(true), "/store"),
        (
            "previous_response_id",
            json!("response-private-marker"),
            "/previous_response_id",
        ),
        (
            "conversation",
            json!({"id": "conversation-private-marker"}),
            "/conversation",
        ),
        ("background", json!(true), "/background"),
    ] {
        let mut payload = json!({"model": "gpt", "input": "hi", "store": false});
        payload[field] = value;
        let error = validate_final_generation_request(
            &payload,
            UpstreamProtocol::Responses,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
        )
        .expect_err("stateful Responses target must be rejected");
        assert_eq!(error.path, expected_path);
        assert!(!error.to_string().contains("private-marker"));
    }

    let missing_store = json!({"model": "gpt", "input": "hi"});
    let error = validate_final_generation_request(
        &missing_store,
        UpstreamProtocol::Responses,
        &ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        },
    )
    .expect_err("unfinalized Responses target must be rejected");
    assert_eq!(error.path, "/store");
}

#[test]
fn responses_finalizer_never_hides_explicit_stateful_patch_controls() {
    for store in [Some(true), Some(false), None] {
        let mut request = json!({
            "model": "gpt",
            "input": "hi",
            "vendor_extension": {"preserved": true}
        });
        if let Some(store) = store {
            request["store"] = json!(store);
        }
        let finalized = finalize_request_data(
            request.clone(),
            UpstreamProtocol::Responses,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            "responses",
        );
        assert_eq!(finalized, request);
        assert_eq!(finalized["vendor_extension"]["preserved"], true);
        let validation = validate_final_generation_request(
            &finalized,
            UpstreamProtocol::Responses,
            &ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
        );
        assert_eq!(validation.is_ok(), store == Some(false));
    }
}

#[test]
fn anthropic_final_validation_accepts_portable_combinations_and_same_wire_extensions() {
    let portable = json!({
        "model": "claude-target",
        "max_tokens": 4096,
        "system": [{"type": "text", "text": "system"}],
        "messages": [
            {"role": "user", "content": "use the tool"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "plan"},
                {"type": "tool_use", "id": "tool-1", "name": "lookup", "input": {"q": "safe"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "tool-1", "content": "done"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aGVsbG8="}},
                {"type": "document", "title": "doc", "source": {"type": "text", "media_type": "text/plain", "data": "hello"}},
                {"type": "text", "text": "continue"}
            ]}
        ],
        "tools": [{
            "name": "lookup",
            "description": "safe description",
            "input_schema": {"type": "object"},
            "strict": true
        }],
        "tool_choice": {"type": "tool", "name": "lookup", "disable_parallel_tool_use": false},
        "thinking": {"type": "adaptive"},
        "output_config": {
            "effort": "high",
            "format": {"type": "json_schema", "schema": {"type": "object"}}
        },
        "temperature": 0.5,
        "top_p": 1.0,
        "top_k": 10,
        "stop_sequences": ["done"],
        "metadata": {"user_id": "safe"},
        "stream": true
    });
    validate_final_generation_request_for_downstream(
        &portable,
        Some(DownstreamProtocol::Openai),
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("portable Anthropic target combination should pass");

    let enabled_thinking = json!({
        "model": "claude-target",
        "max_tokens": 2048,
        "messages": [{"role": "user", "content": "reason"}],
        "thinking": {"type": "enabled", "budget_tokens": 1024}
    });
    validate_final_generation_request_for_downstream(
        &enabled_thinking,
        Some(DownstreamProtocol::Anthropic),
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("enabled Anthropic thinking budget below max_tokens should pass");

    let same_wire_future = json!({
        "model": "claude-target",
        "max_tokens": 64,
        "messages": [{"role": "user", "content": [
            {"type": "future_block", "future": "private-payload-marker"},
            {"type": "document", "source": {"type": "file", "file_id": "file_beta"}}
        ]}],
        "tools": [{"type": "web_search_20990101", "name": "server-search"}]
    });
    validate_final_generation_request_for_downstream(
        &same_wire_future,
        Some(DownstreamProtocol::Anthropic),
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("same-wire future blocks and server tools remain transparent");

    let error = validate_final_generation_request_for_downstream(
        &same_wire_future,
        Some(DownstreamProtocol::Responses),
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect_err("cross-wire future blocks must fail closed");
    assert_eq!(error.path, "/messages/*/content/*/type");
    assert!(!error.to_string().contains("private-payload-marker"));
}

#[test]
fn anthropic_final_validation_rejects_invalid_core_tools_media_and_combinations() {
    let base = json!({
        "model": "claude-target",
        "max_tokens": 64,
        "messages": [{"role": "user", "content": "hello"}]
    });
    let cases = [
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[]}),
            "/messages",
        ),
        (
            json!({"model":"claude-target","max_tokens":0,"messages":[{"role":"user","content":"hello"}]}),
            "/max_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":4294967296_u64,"messages":[{"role":"user","content":"hello"}]}),
            "/max_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":-1,"messages":[{"role":"user","content":"hello"}]}),
            "/max_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":1.5,"messages":[{"role":"user","content":"hello"}]}),
            "/max_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"system","content":"private-payload-marker"}]}),
            "/messages/*/role",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"not base64"}}]}]}),
            "/messages/*/content/*/source",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"missing"}]}]}),
            "/messages/*/content/*/tool_use_id",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"assistant","content":[{"type":"tool_use","id":"dup","name":"one","input":{}},{"type":"tool_use","id":"dup","name":"two","input":{}}]}]}),
            "/messages/*/content/*/id",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"assistant","content":[{"type":"tool_use","id":"call","name":"one","input":{}}]},{"role":"user","content":[{"type":"text","text":"first"},{"type":"tool_result","tool_use_id":"call"}]}]}),
            "/messages/*/content",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"tools":[{"name":"dup","input_schema":{}},{"name":"dup","input_schema":{}}]}),
            "/tools/*/name",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"tools":[{"name":"one","input_schema":{}}],"tool_choice":{"type":"tool","name":"missing"}}),
            "/tool_choice/name",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"thinking":{"type":"enabled","budget_tokens":0}}),
            "/thinking/budget_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":4096,"messages":[{"role":"user","content":"hello"}],"thinking":{"type":"enabled","budget_tokens":1023}}),
            "/thinking/budget_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":1024,"messages":[{"role":"user","content":"hello"}],"thinking":{"type":"enabled","budget_tokens":1024}}),
            "/thinking/budget_tokens",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"thinking":{"type":"disabled"},"output_config":{"effort":"high"}}),
            "/output_config/effort",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"output_config":{"format":{"type":"json_object"}}}),
            "/output_config/format",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"stream":"yes"}),
            "/stream",
        ),
        (
            json!({"model":"claude-target","max_tokens":64,"messages":[{"role":"user","content":"hello"}],"temperature":2}),
            "/temperature",
        ),
    ];

    validate_final_generation_request_for_downstream(
        &base,
        Some(DownstreamProtocol::Openai),
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("baseline request should remain valid");
    for (payload, expected_path) in cases {
        let error = validate_final_generation_request_for_downstream(
            &payload,
            Some(DownstreamProtocol::Openai),
            UpstreamProtocol::Anthropic,
            &ChannelApiIdentity {
                channel_type: ChannelType::Anthropic,
                api_id: ChannelApiId::Messages,
            },
        )
        .expect_err("invalid Anthropic target must fail closed");
        assert_eq!(error.path, expected_path, "payload shape: {payload}");
        assert!(!error.to_string().contains("private-payload-marker"));
    }
}

#[test]
fn anthropic_max_tokens_synthesis_is_cross_wire_only_and_payload_free() {
    let missing = [
        (
            DownstreamProtocol::Openai,
            json!({"model":"alias","messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"alias","input":"hello"}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]}),
        ),
    ];
    for (downstream, payload) in missing {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            payload,
            downstream,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("cross-wire request without output limit should synthesize a target default");
        assert_eq!(transformed.value["max_tokens"], 4096, "{downstream:?}");
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens
                && fact.action == TransformAction::Synthesize
                && fact.safe_summary.is_none()
        }));
    }

    for (downstream, payload, expected) in [
        (
            DownstreamProtocol::Openai,
            json!({"model":"alias","max_tokens":17,"messages":[{"role":"user","content":"hello"}]}),
            17,
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"alias","max_output_tokens":18,"input":"hello"}),
            18,
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"maxOutputTokens":19}}),
            19,
        ),
    ] {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            payload,
            downstream,
            UpstreamProtocol::Anthropic,
            false,
        )
        .expect("explicit output limit should remain explicit");
        assert_eq!(transformed.value["max_tokens"], expected, "{downstream:?}");
        assert!(
            !transformed.summary.facts.iter().any(|fact| {
                fact.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens
            })
        );
    }

    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"claude-alias",
            "messages":[{"role":"user","content":"private-payload-marker"}]
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("same-wire request remains raw until final validation");
    assert!(same_wire.value.get("max_tokens").is_none());
    assert!(
        !same_wire
            .summary
            .facts
            .iter()
            .any(|fact| { fact.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens })
    );
    let error = validate_final_generation_request_for_downstream(
        &same_wire.value,
        Some(DownstreamProtocol::Anthropic),
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect_err("same-wire request must provide max_tokens");
    assert_eq!(error.path, "/max_tokens");
    assert!(!error.to_string().contains("private-payload-marker"));
}
