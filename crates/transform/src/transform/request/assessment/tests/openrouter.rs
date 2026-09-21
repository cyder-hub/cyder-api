//! R10.4 OpenRouter conversation rules and the administrator parameter-support
//! policy fence.
//!
//! Every case is a pure assessment: no network, no database, no second dispatch.
//! The "zero upstream calls" property follows from rejecting before the planner
//! returns a frozen plan; the real Router call-count assertion lives in the
//! proxy regression suite.

use super::*;

fn openrouter(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Openrouter,
        api_id,
    }
}

const ENFORCING: ChannelRequestPolicy = ChannelRequestPolicy {
    enforce_parameter_support: Some(true),
};
const RELAXED: ChannelRequestPolicy = ChannelRequestPolicy {
    enforce_parameter_support: Some(false),
};

fn policy(enforce: Option<bool>) -> ChannelRequestPolicy {
    ChannelRequestPolicy {
        enforce_parameter_support: enforce,
    }
}

fn openai_request() -> Value {
    text_request(DownstreamProtocol::Openai)
}

fn responses_request() -> Value {
    text_request(DownstreamProtocol::Responses)
}

#[test]
fn enforcing_policy_refuses_an_explicit_false_before_any_normalization() {
    let mut payload = openai_request();
    payload["provider"] = json!({"require_parameters": false, "only": ["example-provider"]});
    let before = payload.clone();
    let failure = assess_with_policy(
        payload.clone(),
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        false,
        ENFORCING,
    )
    .expect_err("an explicit false must be refused while the policy is enabled");
    assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
    assert_eq!(payload, before, "the refused body must not be rewritten");
}

#[test]
fn enforcing_policy_injects_true_when_absent_and_keeps_the_caller_routing() {
    // The OpenAI Chat downstream is the surface that can express a `provider`
    // object, so the "caller routing survives" case runs through it.
    let mut payload = openai_request();
    payload["provider"] = json!({"only": ["example-provider"], "allow_fallbacks": true});
    let proof = assess_with_policy(
        payload,
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        false,
        ENFORCING,
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["provider"]["require_parameters"], true);
    assert_eq!(
        proof.payload()["provider"]["only"],
        json!(["example-provider"])
    );
    assert_eq!(proof.payload()["provider"]["allow_fallbacks"], true);
    assert_eq!(proof.policy(), ENFORCING);
    proof.validate_after_patch(proof.payload()).unwrap();

    // Every API materializes the flag when the caller supplies no `provider`
    // object at all. The Responses and Messages downstreams have no field for
    // it, so the gateway is the only writer there.
    for (source, api_id) in [
        (DownstreamProtocol::Openai, ChannelApiId::ChatCompletions),
        (DownstreamProtocol::Openai, ChannelApiId::Responses),
        (DownstreamProtocol::Responses, ChannelApiId::Responses),
        (DownstreamProtocol::Openai, ChannelApiId::Messages),
        (DownstreamProtocol::Anthropic, ChannelApiId::Messages),
    ] {
        let proof = assess_with_policy(
            text_request(source),
            source,
            openrouter(api_id),
            false,
            ENFORCING,
        )
        .unwrap()
        .value;
        assert_eq!(
            proof.payload()["provider"]["require_parameters"],
            true,
            "{source:?}->{api_id:?} must materialize the administrator policy"
        );
        proof.validate_after_patch(proof.payload()).unwrap();
    }
}

#[test]
fn patch_cannot_delete_relax_or_replace_the_frozen_policy_carrier() {
    let cases: Vec<(&str, fn(&mut Value))> = vec![
        ("explicit false", |patched| {
            patched["provider"]["require_parameters"] = json!(false);
        }),
        ("remove the flag", |patched| {
            patched["provider"]
                .as_object_mut()
                .unwrap()
                .remove("require_parameters");
        }),
        ("remove the parent object", |patched| {
            patched.as_object_mut().unwrap().remove("provider");
        }),
        ("replace the parent object", |patched| {
            patched["provider"] = json!({"only": ["example-provider"]});
        }),
        ("wrong parent type", |patched| {
            patched["provider"] = json!("example-provider");
        }),
        ("non boolean flag", |patched| {
            patched["provider"]["require_parameters"] = json!("true");
        }),
        ("null flag", |patched| {
            patched["provider"]["require_parameters"] = Value::Null;
        }),
    ];
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let source = if api_id == ChannelApiId::Responses {
            DownstreamProtocol::Responses
        } else {
            DownstreamProtocol::Openai
        };
        let proof = assess_with_policy(
            text_request(source),
            source,
            openrouter(api_id),
            false,
            ENFORCING,
        )
        .unwrap()
        .value;
        for (label, mutate) in &cases {
            let mut patched = proof.payload().clone();
            mutate(&mut patched);
            let before = patched.clone();
            assert!(
                proof.validate_after_patch(&patched).is_err(),
                "{api_id:?}/{label} must not survive Patch"
            );
            assert_eq!(patched, before, "{api_id:?}/{label} must not be rewritten");
        }
    }
}

#[test]
fn disabled_policy_preserves_all_three_caller_states_and_injects_nothing() {
    for (label, provider) in [
        ("absent", None),
        ("false", Some(json!({"require_parameters": false}))),
        ("true", Some(json!({"require_parameters": true}))),
    ] {
        let mut payload = openai_request();
        if let Some(provider) = &provider {
            payload["provider"] = provider.clone();
        }
        let proof = assess_with_policy(
            payload,
            DownstreamProtocol::Openai,
            openrouter(ChannelApiId::ChatCompletions),
            false,
            RELAXED,
        )
        .unwrap()
        .value;
        assert_eq!(proof.policy(), RELAXED);
        match provider {
            None => assert!(
                proof.payload().get("provider").is_none(),
                "{label}: nothing is injected when the policy is off"
            ),
            Some(provider) => assert_eq!(
                proof.payload()["provider"],
                provider,
                "{label}: a legal caller value is preserved verbatim"
            ),
        }
        // A disabled policy does not freeze the field either.
        let mut patched = proof.payload().clone();
        patched["provider"] = json!({"require_parameters": false});
        proof.validate_after_patch(&patched).unwrap();
    }
    // The absent `Option` policy is the rest of the product and never injects.
    let mut payload = openai_request();
    payload["provider"] = json!({"require_parameters": false});
    let proof = assess_with_policy(
        payload,
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        false,
        ChannelRequestPolicy::default(),
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["provider"]["require_parameters"], false);
}

#[test]
fn retargeting_and_hosted_controls_are_refused_on_the_source_and_after_patch() {
    let source_cases: Vec<(&str, Value)> = vec![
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
        ("tools", json!([{"type": "openrouter:image_generation"}])),
        ("tools", json!([{"type": "openrouter:web_search"}])),
        ("tools", json!([{"type": "image_generation"}])),
    ];
    for (field, value) in &source_cases {
        let mut payload = openai_request();
        payload[field] = value.clone();
        let failure = assess_with_policy(
            payload,
            DownstreamProtocol::Openai,
            openrouter(ChannelApiId::ChatCompletions),
            false,
            ENFORCING,
        )
        .expect_err("a retargeting or hosted control must be refused before dispatch");
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(failure.phase, TransformPhase::RequestEncode);

        // The same control introduced by Patch is refused on the final request.
        let proof = assess_with_policy(
            openai_request(),
            DownstreamProtocol::Openai,
            openrouter(ChannelApiId::ChatCompletions),
            false,
            ENFORCING,
        )
        .unwrap()
        .value;
        let mut patched = proof.payload().clone();
        patched[field] = value.clone();
        assert!(
            proof.validate_after_patch(&patched).is_err(),
            "{field} must not be introduced by Patch"
        );
    }
}

#[test]
fn business_json_that_reuses_control_names_is_never_recursively_refused() {
    let mut payload = openai_request();
    payload["tools"] = json!([{
        "type": "function",
        "function": {
            "name": "echo",
            "description": "Echo business data",
            "parameters": {
                "type": "object",
                "properties": {
                    "models": {"type": "array", "items": {"type": "string"}},
                    "plugins": {"type": "array"},
                    "provider": {"type": "object", "properties": {"require_parameters": {"type": "boolean"}}},
                    "fallbacks": {"type": "array"},
                    "preset": {"type": "string"}
                }
            }
        }
    }]);
    payload["response_format"] = json!({
        "type": "json_schema",
        "json_schema": {
            "name": "business",
            "strict": false,
            "schema": {
                "type": "object",
                "properties": {
                    "route": {"type": "string"},
                    "web_search_options": {"type": "object"}
                }
            }
        }
    });
    payload["messages"] = json!([
        {"role": "user", "content": "hello"},
        {
            "role": "assistant",
            "content": null,
            "tool_calls": [{
                "id": "call_business_1",
                "type": "function",
                "function": {
                    "name": "echo",
                    "arguments": "{\"models\":[\"x\"],\"plugins\":[],\"provider\":{\"require_parameters\":false},\"fallbacks\":[],\"preset\":\"p\"}"
                }
            }]
        },
        {"role": "tool", "tool_call_id": "call_business_1", "content": "{\"route\":\"r\",\"web_search_options\":{}}"}
    ]);
    let proof = assess_with_policy(
        payload,
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        false,
        ENFORCING,
    )
    .unwrap()
    .value;
    // Only the real root control was materialized; business JSON is untouched.
    assert_eq!(proof.payload()["provider"]["require_parameters"], true);
    assert_eq!(
        proof.payload()["tools"][0]["function"]["parameters"]["properties"]["models"],
        json!({"type": "array", "items": {"type": "string"}})
    );
    assert_eq!(
        proof.payload()["messages"][1]["tool_calls"][0]["function"]["arguments"],
        json!(
            "{\"models\":[\"x\"],\"plugins\":[],\"provider\":{\"require_parameters\":false},\"fallbacks\":[],\"preset\":\"p\"}"
        )
    );
    proof.validate_after_patch(proof.payload()).unwrap();
}

#[test]
fn openrouter_responses_refuses_platform_state_before_normalization() {
    for (label, value) in [
        ("store", json!(true)),
        ("previous_response_id", json!("resp_previous")),
    ] {
        let mut payload = responses_request();
        payload[label] = value;
        let failure = assess_with_policy(
            payload,
            DownstreamProtocol::Responses,
            openrouter(ChannelApiId::Responses),
            false,
            ENFORCING,
        )
        .expect_err("platform Responses state must be refused before normalization");
        // The gateway's stateless Responses rule owns this refusal and it runs
        // during request decode, before any normalization or upstream call.
        assert_eq!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput,
            "{label}"
        );
        assert_eq!(failure.phase, TransformPhase::RequestDecode, "{label}");
    }
    let proof = assess_with_policy(
        responses_request(),
        DownstreamProtocol::Responses,
        openrouter(ChannelApiId::Responses),
        false,
        ENFORCING,
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["store"], Value::Bool(false));
    for (label, value) in [
        ("store", json!(true)),
        ("previous_response_id", json!("resp_previous")),
    ] {
        let mut patched = proof.payload().clone();
        patched[label] = value;
        assert!(proof.validate_after_patch(&patched).is_err(), "{label}");
    }
}

#[test]
fn model_and_stream_remain_gateway_owned_for_every_openrouter_api() {
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let source = if api_id == ChannelApiId::Responses {
            DownstreamProtocol::Responses
        } else {
            DownstreamProtocol::Openai
        };
        for stream in [false, true] {
            let proof = assess_with_policy(
                text_request(source),
                source,
                openrouter(api_id),
                stream,
                ENFORCING,
            )
            .unwrap()
            .value;
            assert_eq!(proof.payload()["model"], "upstream-model");
            match proof.payload().get("stream") {
                Some(value) => assert_eq!(value, &Value::Bool(stream), "{api_id:?}"),
                // An Anthropic-shaped target omits a false `stream` instead of
                // writing it; a true one is always materialized.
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
fn patch_cannot_add_chat_image_output_beyond_the_frozen_execution_plan() {
    let proof = assess_with_policy(
        openai_request(),
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        false,
        RELAXED,
    )
    .unwrap()
    .value;
    let mut patched = proof.payload().clone();
    patched["modalities"] = json!(["text", "image"]);
    let error = proof
        .validate_after_patch(&patched)
        .expect_err("Patch cannot enable image output after text-only planning");
    assert_eq!(error.path, "/modalities");

    let mut patched = proof.payload().clone();
    patched["modalities"] = json!(["image", "image"]);
    assert_eq!(
        proof.validate_after_patch(&patched).unwrap_err().path,
        "/modalities"
    );

    let mut source = openai_request();
    source["modalities"] = json!(["text", "image"]);
    let image_proof = assess_with_policy(
        source,
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        false,
        RELAXED,
    )
    .unwrap()
    .value;
    image_proof
        .validate_after_patch(image_proof.payload())
        .expect("the image intent already covered by the frozen plan remains valid");
}

#[test]
fn enforcing_policy_never_forces_or_breaks_the_openai_stream_usage_rule() {
    let mut payload = openai_request();
    payload["stream"] = json!(true);
    let proof = assess_with_policy(
        payload,
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        true,
        ENFORCING,
    )
    .unwrap()
    .value;
    assert!(
        proof.payload().get("stream_options").is_none(),
        "OpenRouter returns usage automatically"
    );
    // A legal explicit caller value survives, and Patch may change it.
    let mut payload = openai_request();
    payload["stream"] = json!(true);
    payload["stream_options"] = json!({"include_usage": false});
    let proof = assess_with_policy(
        payload,
        DownstreamProtocol::Openai,
        openrouter(ChannelApiId::ChatCompletions),
        true,
        ENFORCING,
    )
    .unwrap()
    .value;
    assert_eq!(proof.payload()["stream_options"]["include_usage"], false);
    let mut patched = proof.payload().clone();
    patched["stream_options"] = json!({"include_usage": true});
    proof.validate_after_patch(&patched).unwrap();
    let mut patched = proof.payload().clone();
    patched.as_object_mut().unwrap().remove("stream_options");
    proof.validate_after_patch(&patched).unwrap();
}

#[test]
fn another_channel_never_inherits_the_openrouter_rules_or_policy() {
    // The same payload that OpenRouter refuses stays legal for a plain
    // compatible channel, proving the rules are channel-scoped.
    let mut payload = openai_request();
    payload["provider"] = json!({"require_parameters": false});
    payload["plugins"] = json!([{"id": "web"}]);
    let compatible = ChannelApiIdentity {
        channel_type: ChannelType::OpenaiCompatible,
        api_id: ChannelApiId::ChatCompletions,
    };
    assess_with_policy(
        payload.clone(),
        DownstreamProtocol::Openai,
        compatible,
        false,
        ChannelRequestPolicy::default(),
    )
    .expect("a compatibility channel keeps its own opaque-extension policy");
    assert!(
        assess_with_policy(
            payload,
            DownstreamProtocol::Openai,
            openrouter(ChannelApiId::ChatCompletions),
            false,
            ENFORCING,
        )
        .is_err()
    );
}
