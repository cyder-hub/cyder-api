use super::*;

#[test]
fn three_reasoning_controls_map_to_one_legal_gemini_thinking_form() {
    for (effort, expected) in [
        ("none", json!({"thinkingBudget":0})),
        (
            "minimal",
            json!({"thinkingLevel":"minimal","includeThoughts":true}),
        ),
        ("low", json!({"thinkingLevel":"low","includeThoughts":true})),
        (
            "medium",
            json!({"thinkingLevel":"medium","includeThoughts":true}),
        ),
        (
            "high",
            json!({"thinkingLevel":"high","includeThoughts":true}),
        ),
        (
            "xhigh",
            json!({"thinkingLevel":"high","includeThoughts":true}),
        ),
    ] {
        let result = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "model":"gpt-5","messages":[{"role":"user","content":"reason"}],
                "reasoning_effort":effort
            }),
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
            false,
        );
        if effort == "xhigh" {
            let failure =
                result.expect_err("explicit xhigh must refuse instead of being clipped to high");
            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnsupportedReasoning
            );
            assert!(
                failure
                    .summary
                    .facts
                    .iter()
                    .any(|fact| fact.outcome == TransformOutcomeKind::ExplicitReject
                        && fact.semantic_unit == TransformSemanticUnit::ReasoningContent)
            );
            continue;
        }
        let transformed = result.expect("supported OpenAI reasoning effort must map to Gemini");
        assert_eq!(
            transformed.value["generationConfig"]["thinkingConfig"], expected,
            "{effort}"
        );
        let has_cap_fact = transformed.summary.facts.iter().any(|fact| {
            fact.reason_code == TransformReasonCode::ReasoningEffortClampedToHigh
                && fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.action == TransformAction::Synthesize
                && fact.safe_summary.is_none()
        });
        assert!(!has_cap_fact, "{effort}");
    }

    let responses = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model":"gpt-5","input":"reason",
            "reasoning":{"effort":"xhigh","summary":"auto"}
        }),
        DownstreamProtocol::Responses,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect_err("Responses xhigh must refuse instead of being clipped to high");
    assert_eq!(responses.origin, TransformFailureOrigin::TargetCapability);
    assert_eq!(
        responses.reason_code,
        TransformReasonCode::UnsupportedReasoning
    );
    assert!(responses.summary.facts.iter().any(|fact| {
        fact.reason_code == TransformReasonCode::UnsupportedReasoning
            && fact.outcome == TransformOutcomeKind::ExplicitReject
            && fact.safe_summary.is_none()
    }));

    for budget in [1_u64, u64::from(u32::MAX)] {
        let anthropic = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "model":"claude","max_tokens":4096,
                "messages":[{"role":"user","content":"reason"}],
                "thinking":{"type":"enabled","budget_tokens":budget}
            }),
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect("Anthropic exact budget must map to Gemini");
        assert_eq!(
            anthropic.value["generationConfig"]["thinkingConfig"],
            json!({"thinkingBudget":budget,"includeThoughts":true})
        );
    }

    for effort in ["xhigh", "max"] {
        let anthropic = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "model":"claude","max_tokens":4096,
                "messages":[{"role":"user","content":"reason"}],
                "thinking":{"type":"adaptive"},
                "output_config":{"effort":effort}
            }),
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("Anthropic high-end effort must refuse instead of being clipped to high");
        assert_eq!(anthropic.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(
            anthropic.reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
        assert!(anthropic.summary.facts.iter().any(|fact| {
            fact.reason_code == TransformReasonCode::UnsupportedReasoning
                && fact.outcome == TransformOutcomeKind::ExplicitReject
                && fact.safe_summary.is_none()
        }));
    }
}

#[test]
fn reasoning_range_conflicts_and_dynamic_gemini_budget_fail_closed() {
    const PRIVATE_MARKER: &str = "private-reasoning-request-marker";
    for (protocol, request) in [
        (
            DownstreamProtocol::Openai,
            json!({"model":"gpt-5","messages":[{"role":"user","content":PRIVATE_MARKER}],"reasoning_effort":"future"}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"gpt-5","input":PRIVATE_MARKER,"reasoning":{"effort":"future"}}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":PRIVATE_MARKER}],"thinking":{"type":"enabled","budget_tokens":0}}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":PRIVATE_MARKER}],"thinking":{"type":"enabled","budget_tokens":-1}}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":PRIVATE_MARKER}],"thinking":{"type":"enabled","budget_tokens":4294967296_u64}}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":PRIVATE_MARKER}],"thinking":{"type":"enabled","budget_tokens":1024},"output_config":{"effort":"high"}}),
        ),
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            protocol,
            UpstreamProtocol::Gemini,
            false,
        )
        .expect_err("invalid or unportable reasoning control must reject");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::ReasoningContent
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }

    for thinking_config in [
        json!({"thinkingBudget":-1}),
        json!({"thinkingLevel":"high","futureThinking":true}),
    ] {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            json!({
                "contents":[{"role":"user","parts":[{"text":PRIVATE_MARKER}]}],
                "generationConfig":{"thinkingConfig":thinking_config}
            }),
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Openai,
            false,
        )
        .expect_err("dynamic or unknown Gemini reasoning must reject cross-wire");
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.semantic_unit,
            TransformSemanticUnit::ReasoningContent
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }

    let native = json!({
        "contents":[{"role":"user","parts":[{"text":"reason"}]}],
        "generationConfig":{"thinkingConfig":{
            "thinkingBudget":-1,"includeThoughts":true,"futureThinking":true
        }}
    });
    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        native.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("native dynamic/future Gemini thinking config must remain raw");
    assert_eq!(same_wire.value, native);
    assert_eq!(
        same_wire.summary.facts[0].outcome,
        TransformOutcomeKind::Passthrough
    );
}

#[test]
fn request_reasoning_history_uses_openai_reasoning_content_without_prompt_corruption() {
    const REASONING: &str = "private-request-reasoning-marker";

    let cases = [
        (
            DownstreamProtocol::Gemini,
            json!({
                "contents":[{"role":"model","parts":[
                    {"text":REASONING,"thought":true},
                    {"text":"visible history"}
                ]}]
            }),
        ),
        (
            DownstreamProtocol::Responses,
            json!({
                "model":"reasoning-model",
                "input":[{
                    "type":"reasoning","id":"rs_history",
                    "content":[{"type":"reasoning_text","text":REASONING}],
                    "summary":[],"encrypted_content":null
                }]
            }),
        ),
    ];

    for (source, request) in cases {
        let transformed = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Openai,
            false,
        )
        .unwrap_or_else(|failure| panic!("{source:?}: {failure:?}"));
        let messages = transformed.value["messages"]
            .as_array()
            .expect("OpenAI messages");
        assert!(
            messages
                .iter()
                .any(|message| { message.get("reasoning_content") == Some(&json!(REASONING)) }),
            "{source:?}"
        );
        assert!(
            !messages.iter().any(|message| {
                message.get("content").is_some_and(|content| {
                    content == REASONING || content.to_string().contains(REASONING)
                })
            }),
            "{source:?}"
        );
    }
}

#[test]
fn registered_unrepresentable_gemini_reasoning_conflict_is_rejected_without_payloads() {
    const PRIVATE_MARKER: &str = "conflict-private-marker";
    let failure = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "contents": [{"role": "user", "parts": [{"text": PRIVATE_MARKER}]}],
            "generationConfig": {
                "thinkingConfig": {"thinkingBudget": 1024}
            }
        }),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("registered strong conflicts must fail closed");
    assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
    assert_eq!(failure.phase, TransformPhase::RequestDecode);
    assert_eq!(
        failure.semantic_unit,
        TransformSemanticUnit::ReasoningContent
    );
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::UnsupportedReasoning
    );
    assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
}

#[test]
fn contradictory_anthropic_reasoning_controls_are_rejected() {
    let failure = transform_request_data(
        &crate::test_transform_context(),
        json!({
            "model": "claude",
            "messages": [{"role": "user", "content": "hello"}],
            "max_tokens": 64,
            "thinking": {"type": "disabled"},
            "output_config": {"effort": "high"}
        }),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .expect_err("disabled thinking and positive effort are contradictory");

    assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::UnsupportedReasoning
    );
}

#[test]
fn anthropic_thinking_response_preserves_text_but_never_leaks_signature_cross_wire() {
    const THINKING: &str = "private-reasoning-marker";
    const SIGNATURE: &str = "private-signature-marker";
    let source = json!({
        "id":"msg_reasoning","type":"message","role":"assistant",
        "content":[
            {"type":"thinking","thinking":THINKING,"signature":SIGNATURE},
            {"type":"text","text":"public answer"}
        ],
        "model":"claude-sonnet","stop_reason":"end_turn","stop_sequence":null,
        "usage":{"input_tokens":1,"output_tokens":2}
    });

    let same_wire = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    )
    .expect("Anthropic thinking response must remain raw same-wire");
    assert_eq!(same_wire.value.0, source);
    assert!(same_wire.value.0.to_string().contains(SIGNATURE));

    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let transformed = transform_result(
            &crate::test_transform_context(),
            source.clone(),
            UpstreamProtocol::Anthropic,
            downstream,
        )
        .expect("portable Anthropic thinking text must transform cross-wire");
        let encoded = transformed.value.0.to_string();
        assert!(!encoded.contains(SIGNATURE), "{downstream:?}");
        assert!(encoded.contains(THINKING), "{downstream:?}");
        if downstream == DownstreamProtocol::Gemini {
            assert!(encoded.contains("\"thought\":true"));
        }
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::ReasoningContent
                && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.action == TransformAction::Drop
                && fact.reason_code == TransformReasonCode::UnsupportedReasoning
                && fact.safe_summary.is_none()
        }));
    }
}

#[test]
fn anthropic_redacted_and_unknown_reasoning_blocks_are_raw_same_wire_and_fail_cross_wire() {
    const PRIVATE_MARKER: &str = "opaque-private-reasoning-marker";
    for block in [
        json!({"type":"redacted_thinking","data":PRIVATE_MARKER}),
        json!({"type":"future_reasoning","opaque":PRIVATE_MARKER}),
    ] {
        let source = json!({
            "id":"msg_opaque","type":"message","role":"assistant",
            "content":[block],"model":"claude-sonnet","stop_reason":"end_turn",
            "stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":1}
        });
        let same_wire = transform_result(
            &crate::test_transform_context(),
            source.clone(),
            UpstreamProtocol::Anthropic,
            DownstreamProtocol::Anthropic,
        )
        .expect("unknown Anthropic reasoning block must remain raw same-wire");
        assert_eq!(same_wire.value.0, source);
        assert!(same_wire.value.0.to_string().contains(PRIVATE_MARKER));
        assert!(same_wire.summary.facts.iter().any(|fact| {
            fact.outcome == TransformOutcomeKind::ObservationDegraded && fact.safe_summary.is_some()
        }));

        for downstream in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Gemini,
        ] {
            let failure = transform_result(
                &crate::test_transform_context(),
                source.clone(),
                UpstreamProtocol::Anthropic,
                downstream,
            )
            .expect_err("opaque Anthropic reasoning must fail closed cross-wire");
            assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
            assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
        }
    }
}

#[test]
fn responses_visible_reasoning_maps_without_leaking_encrypted_content() {
    const ENCRYPTED_MARKER: &str = "encrypted-private-reasoning-marker";
    let source = json!({
        "id":"resp_reasoning","object":"response","created_at":1,
        "status":"completed","model":"gpt-5",
        "output":[
            {"type":"reasoning","id":"rs_1","content":[],
             "summary":[{"type":"summary_text","text":"visible summary"}],
             "encrypted_content":ENCRYPTED_MARKER},
            {"type":"message","id":"msg_1","status":"completed","role":"assistant",
             "content":[{"type":"output_text","text":"answer","annotations":[],"logprobs":[]}]}
        ],
        "usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3,
                 "input_tokens_details":{"cached_tokens":0},
                 "output_tokens_details":{"reasoning_tokens":1}}
    });

    let native = transform_result(
        &crate::test_transform_context(),
        source.clone(),
        UpstreamProtocol::Responses,
        DownstreamProtocol::Responses,
    )
    .expect("native Responses reasoning must pass through");
    assert_eq!(native.value.0, source);

    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let transformed = transform_result(
            &crate::test_transform_context(),
            source.clone(),
            UpstreamProtocol::Responses,
            downstream,
        )
        .expect("portable visible reasoning must transform");
        let serialized = serde_json::to_string(&transformed.value.0).expect("JSON");
        assert!(!serialized.contains(ENCRYPTED_MARKER), "{downstream:?}");
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.outcome == TransformOutcomeKind::ControlledLossMinor && fact.safe_summary.is_none()
        }));
        assert!(serialized.contains("visible summary"), "{downstream:?}");
        assert!(serialized.contains("answer"));
    }
}
