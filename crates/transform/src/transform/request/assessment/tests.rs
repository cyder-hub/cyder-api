use super::*;
use cyder_domain::channel::{ChannelApiId, ChannelRequestPolicy, ChannelType};
use serde_json::json;

mod advanced;
mod newapi;
mod ollama_cloud;
mod xai;
const REQUEST_RULE_GENERATION_APIS: usize = 34;
/// Cross-channel request matrices cover only the channels whose request rules
/// exist in the current transform. This is the single place that admits a
/// declared channel, so a channel cannot silently join the matrices
/// before its own rules land.
pub(super) const fn pending_channel_request_rules(channel: ChannelType) -> bool {
    match channel {
        // lands in task 5.
        ChannelType::Openrouter => false,
        ChannelType::OpencodeZen => false,
        _ => false,
    }
}

/// Shared historical codec matrix. New channels have their own direct-contract
/// matrices because their budget and hosted-control semantics differ.
pub(super) fn request_rule_channels() -> Vec<ChannelType> {
    ChannelType::ALL
        .into_iter()
        .filter(|channel| {
            !pending_channel_request_rules(*channel)
                && !matches!(
                    channel,
                    ChannelType::Xai | ChannelType::NewApi | ChannelType::OllamaCloud
                )
        })
        .collect()
}

#[test]
fn declared_channels_refuse_every_conversation_mode_until_implemented() {
    // A declared channel without request rules must refuse every conversation
    // mode on every downstream protocol and both stream modes, and the refusal
    // must be a pre-dispatch target-capability rejection rather than a silent
    // passthrough or a fallback to another brand's adapter.
    let pending = ChannelType::ALL
        .into_iter()
        .filter(|channel| pending_channel_request_rules(*channel))
        .collect::<Vec<_>>();
    let mut refused = 0;
    for channel_type in pending.iter().copied() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            for source in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ] {
                for stream in [false, true] {
                    let payload = text_request(source);
                    let failure = match assess(payload, source, target, stream) {
                        Ok(_) => panic!(
                            "an unimplemented channel must refuse every conversation mode: {target:?}/{source:?}/stream={stream}"
                        ),
                        Err(failure) => failure,
                    };
                    assert_eq!(
                        failure.origin,
                        cyder_domain::request_evidence::TransformFailureOrigin::TargetCapability,
                        "{target:?}/{source:?}/{stream}"
                    );
                    refused += 1;
                }
            }
        }
    }
    assert_eq!(
        refused,
        pending
            .iter()
            .map(|channel| {
                channel
                    .definition()
                    .apis
                    .iter()
                    .filter(|api| api.implements_operation(RequestOperation::Conversation))
                    .count()
            })
            .sum::<usize>()
            * 4
            * 2
    );
}

mod cliproxyapi;
mod opencode_zen;
mod openrouter;
mod shapes;
mod siliconflow;

#[test]
fn clinepass_responses_plain_thought_and_tool_history_keeps_its_dedicated_carrier() {
    let mut request = text_request(DownstreamProtocol::Responses);
    request["input"] = json!([
        {"type":"reasoning","id":"rs-1","content":[{"type":"reasoning_text","text":"supplied thought"}],"summary":[]},
        {"type":"message","role":"assistant","content":"answer"},
        {"type":"function_call","id":"fc-1","call_id":"call-1","name":"lookup","arguments":"{\"k\":1}"},
        {"type":"function_call","id":"fc-2","call_id":"call-2","name":"lookup","arguments":"{\"k\":2}"},
        {"type":"function_call_output","call_id":"call-1","output":"{\"ok\":true}"},
        {"type":"function_call_output","call_id":"call-2","output":"{\"ok\":false}"},
        {"type":"message","role":"user","content":"summarize"}
    ]);
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    let result = assess(request, DownstreamProtocol::Responses, target, false)
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    let messages = result.value.payload()["messages"].as_array().unwrap();
    assert_eq!(
        messages
            .iter()
            .filter_map(|message| message["reasoning_content"].as_str())
            .collect::<String>(),
        "supplied thought"
    );
    assert!(
        messages
            .iter()
            .any(|message| message["tool_call_id"] == "call-1")
    );
}

#[test]
fn deepseek_gemini_json_tool_history_refuses_chat_text_downgrade() {
    let request = json!({"contents":[
        {"role":"user","parts":[{"text":"lookup"}]},
        {"role":"model","parts":[{"text":"supplied thought","thought":true},{"text":"answer"},
            {"functionCall":{"id":"call-1","name":"lookup","args":{"k":1}}},
            {"functionCall":{"id":"call-2","name":"lookup","args":{"k":2}}}]},
        {"role":"user","parts":[{"functionResponse":{"id":"call-1","name":"lookup","response":{"ok":true}}},
            {"functionResponse":{"id":"call-2","name":"lookup","response":{"ok":false}}},{"text":"summarize"}]}
    ],"tools":[{"functionDeclarations":[{"name":"lookup","parameters":{"type":"object","properties":{"k":{"type":"integer"}}}}]}]});
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let failure = assess(request.clone(), DownstreamProtocol::Gemini, target, false).unwrap_err();
    assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolResult);
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::DeterministicTextDowngrade
    );
    for api_id in [ChannelApiId::Responses] {
        let target = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        let failure =
            assess(request.clone(), DownstreamProtocol::Gemini, target, false).unwrap_err();
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(
            failure.summary.control_fact().unwrap().action,
            TransformAction::Reject
        );
    }
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    let result = assess(request, DownstreamProtocol::Gemini, target, false).unwrap();
    assert_eq!(
        result.value.payload()["messages"][1]["content"][0]["thinking"],
        "supplied thought"
    );
    assert_eq!(
        result.value.payload()["messages"][1]["content"][2]["id"],
        "call-1"
    );
}

#[test]
fn deepseek_responses_tool_history_keeps_thought_in_its_original_assistant_turn() {
    let mut request = text_request(DownstreamProtocol::Responses);
    request["input"] = json!([
        {"type":"message","role":"user","content":"first question"},
        {"type":"reasoning","id":"rs-1","content":[{"type":"reasoning_text","text":"first thought"}],"summary":[]},
        {"type":"message","role":"assistant","content":"first answer"},
        {"type":"function_call","id":"fc-1","call_id":"call-1","name":"lookup","arguments":"{\"k\":1}"},
        {"type":"function_call_output","call_id":"call-1","output":"{\"ok\":true}"},
        {"type":"message","role":"user","content":"second question"},
        {"type":"reasoning","id":"rs-2","content":[{"type":"reasoning_text","text":"second thought"}],"summary":[]},
        {"type":"message","role":"assistant","content":"second answer"}
    ]);
    request["tools"] = json!([{"type":"function","name":"lookup","parameters":{"type":"object","properties":{"k":{"type":"integer"}}}}]);
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let assessed = assess(request, DownstreamProtocol::Responses, target, false).unwrap();
    let messages = assessed.value.payload()["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 5);
    assert_eq!(messages[1]["reasoning_content"], "first thought");
    assert_eq!(messages[1]["content"], "first answer");
    assert_eq!(messages[1]["tool_calls"][0]["id"], "call-1");
    assert_eq!(messages[2]["role"], "tool");
    assert_eq!(messages[2]["tool_call_id"], "call-1");
    assert_eq!(messages[4]["reasoning_content"], "second thought");
    assert_eq!(messages[4]["content"], "second answer");
}

#[test]
fn deepseek_anthropic_tool_history_preserves_two_results_and_followup_text() {
    let request = json!({"model":"upstream-model","max_tokens":128,"tools":[{"name":"lookup","input_schema":{"type":"object","properties":{"k":{"type":"integer"}}}}],"messages":[
        {"role":"user","content":"lookup"},
        {"role":"assistant","content":[{"type":"thinking","thinking":"supplied thought"},{"type":"text","text":"answer"},
            {"type":"tool_use","id":"call-1","name":"lookup","input":{"k":1}},
            {"type":"tool_use","id":"call-2","name":"lookup","input":{"k":2}}]},
        {"role":"user","content":[{"type":"tool_result","tool_use_id":"call-1","content":"{\"ok\":true}"},
            {"type":"tool_result","tool_use_id":"call-2","content":"{\"ok\":false}"},{"type":"text","text":"summarize"}]}
    ]});
    let context = crate::test_transform_context();
    let encoded = super::super::transform::transform_deepseek_request_data(
        &context,
        request.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
        false,
    )
    .unwrap();
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    validate_final_generation_request(&encoded.value, UpstreamProtocol::Openai, &target)
        .unwrap_or_else(|error| panic!("{error:?}: {}", encoded.value));
    let messages = encoded.value["messages"].as_array().unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|message| message["role"] == "tool")
            .count(),
        2
    );
    assert_eq!(messages.last().unwrap()["content"], "summarize");
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    let result = assess(request, DownstreamProtocol::Anthropic, target, false).unwrap();
    let messages = result.value.payload()["messages"].as_array().unwrap();
    assert_eq!(messages[1]["reasoning_content"], "supplied thought");
    assert_eq!(messages[1]["tool_calls"].as_array().unwrap().len(), 2);
    assert_eq!(messages[2]["tool_call_id"], "call-1");
    assert_eq!(messages[3]["tool_call_id"], "call-2");
    assert_eq!(messages[4]["content"], "summarize");
}

fn text_request(source: DownstreamProtocol) -> Value {
    match source {
        DownstreamProtocol::Openai => {
            json!({"model":"public-model","messages":[{"role":"user","content":"PRIVATE_BODY_MARKER"}],"max_tokens":128})
        }
        DownstreamProtocol::Responses => {
            json!({"model":"public-model","input":"PRIVATE_BODY_MARKER","max_output_tokens":128,"store":false})
        }
        DownstreamProtocol::Anthropic => {
            json!({"model":"public-model","messages":[{"role":"user","content":"PRIVATE_BODY_MARKER"}],"max_tokens":128})
        }
        DownstreamProtocol::Gemini => {
            json!({"contents":[{"parts":[{"text":"PRIVATE_BODY_MARKER"}]}],"generationConfig":{"maxOutputTokens":128,"candidateCount":1}})
        }
    }
}

fn assess(
    payload: Value,
    source: DownstreamProtocol,
    target: ChannelApiIdentity,
    stream: bool,
) -> TransformResult<GenerationRequestAssessment> {
    // Manager enables the OpenRouter parameter-support policy by default, so
    // the shared cross-channel matrices exercise that default.
    let policy = if target.channel_type == ChannelType::Openrouter {
        ChannelRequestPolicy {
            enforce_parameter_support: Some(true),
            force_openai_stream_usage: false,
        }
    } else {
        ChannelRequestPolicy::default()
    };
    assess_with_policy(payload, source, target, stream, policy)
}

fn assess_with_policy(
    payload: Value,
    source: DownstreamProtocol,
    target: ChannelApiIdentity,
    stream: bool,
    policy: ChannelRequestPolicy,
) -> TransformResult<GenerationRequestAssessment> {
    assess_generation_request(
        &crate::test_transform_context(),
        payload,
        source,
        target,
        if target.channel_type == ChannelType::Clinepass {
            "cline-pass/upstream-model"
        } else {
            "upstream-model"
        },
        stream,
        policy,
    )
}

#[test]
fn all_generation_apis_assess_each_downstream_without_guessing_channel_identity() {
    let mut apis = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            apis += 1;
            for source in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ] {
                for is_stream in [false, true] {
                    let target = ChannelApiIdentity {
                        channel_type,
                        api_id: api.id,
                    };
                    let mut payload = text_request(source);
                    if channel_type == ChannelType::Siliconflow {
                        match source {
                            DownstreamProtocol::Responses => {
                                payload.as_object_mut().unwrap().remove("max_output_tokens");
                            }
                            DownstreamProtocol::Gemini => {
                                payload["generationConfig"]
                                    .as_object_mut()
                                    .unwrap()
                                    .remove("maxOutputTokens");
                            }
                            _ => {}
                        }
                    }
                    if source != DownstreamProtocol::Gemini {
                        payload["stream"] = json!(is_stream);
                    }
                    let result = assess(payload, source, target, is_stream)
                        .unwrap_or_else(|failure| panic!("{source:?}->{target:?}: {failure:?}"));
                    let proof = &result.value;
                    assert_eq!(proof.target_api(), target);
                    assert_eq!(proof.target_contract(), api.request_contract);
                    assert!(proof.retained_parameter_actions().len() <= 6);
                    assert_eq!(proof.omitted_diagnostic_count(), 0);
                    assert!(!format!("{proof:?}").contains("PRIVATE_BODY_MARKER"));
                    assert!(!format!("{proof:?}").contains("upstream-model"));
                    if api.request_contract.wire_protocol() != UpstreamProtocol::Gemini {
                        assert_eq!(
                            proof.payload()["model"],
                            if target.channel_type == ChannelType::Clinepass {
                                "cline-pass/upstream-model"
                            } else {
                                "upstream-model"
                            }
                        );
                        assert!(
                            proof
                                .retained_parameter_actions()
                                .contains(&GenerationParameterAction::ExplicitOverride)
                        );
                    }
                    let wire = api.request_contract.wire_protocol();
                    validate_final_generation_request_for_downstream(
                        proof.payload(),
                        Some(source),
                        wire,
                        &target,
                    )
                    .unwrap();
                }
            }
        }
    }
    assert_eq!(apis, REQUEST_RULE_GENERATION_APIS);
}

#[test]
fn all_generation_apis_preserve_portable_tools_and_refuse_unmapped_critical_constraints() {
    let mut cells = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            let wire = api.request_contract.wire_protocol();
            for source in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
            ] {
                for stream in [false, true] {
                    let mut portable = text_request(source);
                    if channel_type == ChannelType::Siliconflow
                        && source == DownstreamProtocol::Responses
                    {
                        portable
                            .as_object_mut()
                            .unwrap()
                            .remove("max_output_tokens");
                    }
                    portable["stream"] = json!(stream);
                    let schema = json!({"type":"object","properties":{"google":{"type":"string"},"temperature":{"const":900}},"additionalProperties":false});
                    let strict_pointer = match source {
                        DownstreamProtocol::Openai => {
                            portable["tools"] = json!([{"type":"function","function":{"name":"lookup","parameters":schema}}]);
                            "/tools/0/function/strict"
                        }
                        DownstreamProtocol::Responses => {
                            portable["tools"] =
                                json!([{"type":"function","name":"lookup","parameters":schema}]);
                            "/tools/0/strict"
                        }
                        DownstreamProtocol::Anthropic => {
                            portable["tools"] = json!([{"name":"lookup","input_schema":schema}]);
                            "/tools/0/strict"
                        }
                        _ => unreachable!(),
                    };
                    let positive = assess(portable.clone(), source, target, stream).unwrap_or_else(
                        |failure| panic!("portable {source:?}->{target:?}/{stream}: {failure:?}"),
                    );
                    let target_schema = match wire {
                        UpstreamProtocol::Openai => {
                            &positive.value.payload()["tools"][0]["function"]["parameters"]
                        }
                        UpstreamProtocol::Responses => {
                            &positive.value.payload()["tools"][0]["parameters"]
                        }
                        UpstreamProtocol::Anthropic => {
                            &positive.value.payload()["tools"][0]["input_schema"]
                        }
                        UpstreamProtocol::Gemini => {
                            &positive.value.payload()["tools"][0]["functionDeclarations"][0]["parameters"]
                        }
                    };
                    assert_eq!(target_schema, &schema, "{source:?}->{target:?}");
                    cells += 1;
                    let mut strict = portable.clone();
                    let parent = strict_pointer.rsplit_once('/').unwrap().0;
                    strict.pointer_mut(parent).unwrap()["strict"] = json!(true);
                    let result = assess(strict, source, target, stream);
                    if wire == UpstreamProtocol::Gemini
                        || channel_type == ChannelType::Deepseek
                        || channel_type == ChannelType::Siliconflow
                            && api.id == ChannelApiId::Messages
                    {
                        let failure =
                            result.expect_err("critical strict tool semantics must not disappear");
                        assert!(
                            matches!(
                                failure.reason_code,
                                TransformReasonCode::ToolStrictnessNotPortable
                                    | TransformReasonCode::InvalidProtocolShape
                            ),
                            "{failure:?}"
                        );
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                    } else {
                        let positive = result.unwrap_or_else(|failure| {
                            panic!("strict {source:?}->{target:?}: {failure:?}")
                        });
                        let pointer = if wire == UpstreamProtocol::Openai {
                            "/tools/0/function/strict"
                        } else {
                            "/tools/0/strict"
                        };
                        assert_eq!(
                            positive.value.payload().pointer(pointer),
                            Some(&json!(true))
                        );
                    }
                    cells += 1;
                    if source == DownstreamProtocol::Anthropic {
                        portable["tool_choice"] =
                            json!({"type":"auto","disable_parallel_tool_use":true});
                    } else {
                        portable["parallel_tool_calls"] = json!(false);
                    }
                    let result = assess(portable, source, target, stream);
                    if wire == UpstreamProtocol::Gemini || channel_type == ChannelType::Deepseek {
                        let failure =
                            result.expect_err("critical parallel policy must not disappear");
                        assert_eq!(
                            failure.reason_code,
                            TransformReasonCode::ParallelToolPolicyNotPortable
                        );
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                    } else if channel_type == ChannelType::Gemini {
                        let failure = result.expect_err(
                            "the closed openai_chat contract has no registered parallel policy",
                        );
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                        assert_eq!(
                            failure.reason_code,
                            TransformReasonCode::InvalidProtocolShape
                        );
                    } else if channel_type == ChannelType::Siliconflow
                        && api.id == ChannelApiId::ChatCompletions
                    {
                        let failure = result.expect_err(
                            "SiliconFlow Chat does not declare a parallel tool control",
                        );
                        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                        assert!(matches!(
                            failure.reason_code,
                            TransformReasonCode::UnknownSemanticUnit
                                | TransformReasonCode::InvalidProtocolShape
                        ));
                    } else {
                        let positive = result.unwrap_or_else(|failure| {
                            panic!("parallel {source:?}->{target:?}: {failure:?}")
                        });
                        if wire == UpstreamProtocol::Anthropic {
                            assert_eq!(
                                positive.value.payload()["tool_choice"]["disable_parallel_tool_use"],
                                true
                            );
                        } else {
                            assert_eq!(positive.value.payload()["parallel_tool_calls"], false);
                        }
                    }
                    cells += 1;
                }
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 18);
}

#[test]
fn all_generation_apis_check_strict_schema_constraints_and_business_property_boundaries() {
    let safe_schema = json!({"type":"object","properties":{
        "propertyOrdering":{"type":"string"},"pattern":{"type":"string"},
        "google":{"type":"number","minimum":0,"maximum":10}
    },"required":["propertyOrdering"],"additionalProperties":false,
        "vendor_schema_keyword":{"pattern":"business","propertyOrdering":"business"}});
    let mut cells = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            let wire = api.request_contract.wire_protocol();
            for source in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ] {
                for stream in [false, true] {
                    for unsupported in [false, true] {
                        let mut schema = safe_schema.clone();
                        if unsupported {
                            schema["properties"]["pattern"]["pattern"] =
                                json!("^PRIVATE_SCHEMA_MARKER$");
                        }
                        let mut payload = text_request(source);
                        if channel_type == ChannelType::Siliconflow {
                            match source {
                                DownstreamProtocol::Responses => {
                                    payload.as_object_mut().unwrap().remove("max_output_tokens");
                                }
                                DownstreamProtocol::Gemini => {
                                    payload["generationConfig"]
                                        .as_object_mut()
                                        .unwrap()
                                        .remove("maxOutputTokens");
                                }
                                _ => {}
                            }
                        }
                        match source {
                            DownstreamProtocol::Openai => {
                                payload["response_format"] = json!({"type":"json_schema","json_schema":{"name":"answer","schema":schema,"strict":true}})
                            }
                            DownstreamProtocol::Responses => {
                                payload["text"] = json!({"format":{"type":"json_schema","name":"answer","schema":schema,"strict":true}})
                            }
                            DownstreamProtocol::Anthropic => {
                                payload["output_config"] =
                                    json!({"format":{"type":"json_schema","schema":schema}})
                            }
                            DownstreamProtocol::Gemini => {
                                payload["generationConfig"]["responseMimeType"] =
                                    json!("application/json");
                                payload["generationConfig"]["responseJsonSchema"] = schema.clone();
                            }
                        }
                        if source != DownstreamProtocol::Gemini {
                            payload["stream"] = json!(stream);
                        }
                        let result = assess(payload, source, target, stream);
                        let gemini_subset_target = wire == UpstreamProtocol::Gemini
                            && source != DownstreamProtocol::Gemini
                            || channel_type == ChannelType::Gemini
                                && wire == UpstreamProtocol::Openai;
                        if channel_type == ChannelType::Siliconflow
                            && api.id == ChannelApiId::Messages
                        {
                            let failure = result.expect_err(
                                "SiliconFlow Messages has no structured output request control",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                        } else if channel_type == ChannelType::Deepseek
                            && wire != UpstreamProtocol::Responses
                        {
                            let failure = result.expect_err(
                                "this DeepSeek API has no declared JSON Schema output contract",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                        } else if unsupported && gemini_subset_target {
                            let failure = result.expect_err("a strict assertion without an equivalent declared mapping must refuse");
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert!(!format!("{failure:?}").contains("PRIVATE_SCHEMA_MARKER"));
                        } else {
                            let positive = result.unwrap_or_else(|failure| {
                                panic!("{source:?}->{target:?}/{stream}/{unsupported}: {failure:?}")
                            });
                            let (mapped, strict) = match wire {
                                UpstreamProtocol::Openai => (
                                    &positive.value.payload()["response_format"]["json_schema"]["schema"],
                                    positive.value.payload()["response_format"]["json_schema"]["strict"]
                                        == true,
                                ),
                                UpstreamProtocol::Responses => (
                                    &positive.value.payload()["text"]["format"]["schema"],
                                    positive.value.payload()["text"]["format"]["strict"] == true,
                                ),
                                UpstreamProtocol::Anthropic => (
                                    &positive.value.payload()["output_config"]["format"]["schema"],
                                    true,
                                ),
                                UpstreamProtocol::Gemini => (
                                    &positive.value.payload()["generationConfig"]["responseJsonSchema"],
                                    true,
                                ),
                            };
                            assert_eq!(mapped, &schema, "{source:?}->{target:?}");
                            assert!(strict);
                            positive
                                .value
                                .validate_after_patch(positive.value.payload())
                                .unwrap();
                            if !unsupported && gemini_subset_target {
                                let mut patched = positive.value.payload().clone();
                                let pointer = if wire == UpstreamProtocol::Openai {
                                    "/response_format/json_schema/schema/properties/pattern"
                                } else {
                                    "/generationConfig/responseJsonSchema/properties/pattern"
                                };
                                patched.pointer_mut(pointer).unwrap()["pattern"] =
                                    json!("^PRIVATE_SCHEMA_MARKER$");
                                let before = patched.clone();
                                let error =
                                    positive.value.validate_after_patch(&patched).expect_err(
                                        "post-Patch cannot introduce unportable strict assertions",
                                    );
                                assert!(!format!("{error:?}").contains("PRIVATE_SCHEMA_MARKER"));
                                assert_eq!(patched, before);
                            }
                        }
                        cells += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 16);
}

#[test]
fn all_generation_apis_preserve_bundled_schema_refs_or_refuse_unmapped_reference_semantics() {
    let fixtures = [
        (
            json!({"$id":"https://example.com/root","$defs":{
            "a":{"$id":"a","$defs":{"value":{"$anchor":"shared","type":"string"}},"$ref":"#shared"},
            "b":{"$id":"b","$defs":{"value":{"$anchor":"shared","type":"integer"}},"$ref":"#shared"}
        },"type":"object","properties":{"a":{"$ref":"a"},"b":{"$ref":"https://example.com/b"}}}),
            false,
        ),
        (
            json!({"$defs":{"雪 answer":{"type":"string","default":{"$id":42,"$anchor":true}}},"$ref":"#/$defs/%E9%9B%AA%20answer"}),
            false,
        ),
        (
            json!({"$defs":{"answer":{"type":"string"},"embedded":{"$id":"https://example.com/PRIVATE_SCHEMA_MARKER","$ref":"#/$defs/answer"}}}),
            true,
        ),
        (
            json!({"$defs":{"answer":{"default":{"type":"string"}}},"$ref":"#/$defs/answer/default"}),
            true,
        ),
    ];
    let mut cells = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            let wire = api.request_contract.wire_protocol();
            for source in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ] {
                for stream in [false, true] {
                    for (schema, unsupported) in &fixtures {
                        let mut payload = text_request(source);
                        if channel_type == ChannelType::Siliconflow {
                            match source {
                                DownstreamProtocol::Responses => {
                                    payload.as_object_mut().unwrap().remove("max_output_tokens");
                                }
                                DownstreamProtocol::Gemini => {
                                    payload["generationConfig"]
                                        .as_object_mut()
                                        .unwrap()
                                        .remove("maxOutputTokens");
                                }
                                _ => {}
                            }
                        }
                        match source {
                            DownstreamProtocol::Openai => {
                                payload["response_format"] = json!({"type":"json_schema","json_schema":{"name":"answer","schema":schema,"strict":true}})
                            }
                            DownstreamProtocol::Responses => {
                                payload["text"] = json!({"format":{"type":"json_schema","name":"answer","schema":schema,"strict":true}})
                            }
                            DownstreamProtocol::Anthropic => {
                                payload["output_config"] =
                                    json!({"format":{"type":"json_schema","schema":schema}})
                            }
                            DownstreamProtocol::Gemini => {
                                payload["generationConfig"]["responseMimeType"] =
                                    json!("application/json");
                                payload["generationConfig"]["responseJsonSchema"] = schema.clone();
                            }
                        }
                        if source != DownstreamProtocol::Gemini {
                            payload["stream"] = json!(stream);
                        }
                        let subset_target = wire == UpstreamProtocol::Gemini
                            && source != DownstreamProtocol::Gemini
                            || channel_type == ChannelType::Gemini
                                && wire == UpstreamProtocol::Openai;
                        let result = assess(payload, source, target, stream);
                        if channel_type == ChannelType::Siliconflow
                            && api.id == ChannelApiId::Messages
                        {
                            let failure = result.expect_err(
                                "SiliconFlow Messages has no structured output request control",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                        } else if channel_type == ChannelType::Deepseek
                            && wire != UpstreamProtocol::Responses
                        {
                            let failure = result.expect_err(
                                "this DeepSeek API has no declared JSON Schema output contract",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                        } else if *unsupported && subset_target {
                            let failure = result.expect_err(
                                "unreliable strict Schema references must refuse before dispatch",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert!(!format!("{failure:?}").contains("PRIVATE_SCHEMA_MARKER"));
                        } else {
                            let positive = result.unwrap_or_else(|failure| {
                                panic!("{source:?}->{target:?}/{stream}/{unsupported}: {failure:?}")
                            });
                            let position = match wire {
                                UpstreamProtocol::Openai => "/response_format/json_schema/schema",
                                UpstreamProtocol::Responses => "/text/format/schema",
                                UpstreamProtocol::Anthropic => "/output_config/format/schema",
                                UpstreamProtocol::Gemini => "/generationConfig/responseJsonSchema",
                            };
                            assert_eq!(positive.value.payload().pointer(position), Some(schema));
                            positive
                                .value
                                .validate_after_patch(positive.value.payload())
                                .unwrap();
                            if subset_target {
                                let mut patched = positive.value.payload().clone();
                                *patched.pointer_mut(position).unwrap() = fixtures[3].0.clone();
                                let before = patched.clone();
                                positive.value.validate_after_patch(&patched).expect_err("post-Patch Schema cannot reinterpret opaque business data as a reference target");
                                assert_eq!(patched, before);
                            }
                        }
                        cells += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 32);
}

#[test]
fn all_generation_apis_preserve_real_tool_media_or_refuse_text_only_history() {
    let mut cells = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            let wire = api.request_contract.wire_protocol();
            for source in [DownstreamProtocol::Responses, DownstreamProtocol::Anthropic] {
                for stream in [false, true] {
                    for media in ["text", "image", "pdf"] {
                        let content = match (source, media) {
                            (_, "text") => json!("typed result"),
                            (DownstreamProtocol::Responses, "image")
                                if channel_type == ChannelType::Deepseek
                                    && wire == UpstreamProtocol::Responses =>
                            {
                                json!([{"type":"input_image","image_url":"data:image/png;base64,ZmFrZQ=="}])
                            }
                            (DownstreamProtocol::Responses, "image") => {
                                json!([{"type":"image","image_url":"data:image/png;base64,ZmFrZQ=="}])
                            }
                            (DownstreamProtocol::Responses, "pdf") => {
                                json!([{"type":"file","filename":"fixture.pdf","file_url":"data:application/pdf;base64,ZmFrZQ=="}])
                            }
                            (DownstreamProtocol::Anthropic, "image") => {
                                json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}}])
                            }
                            (DownstreamProtocol::Anthropic, "pdf") => {
                                json!([{"type":"document","title":"fixture.pdf","source":{"type":"base64","media_type":"application/pdf","data":"ZmFrZQ=="}}])
                            }
                            _ => unreachable!(),
                        };
                        let mut payload = match source {
                            DownstreamProtocol::Responses => {
                                json!({"model":"public-model","input":[{"type":"function_call","call_id":"call-media","name":"lookup","arguments":"{}"},{"type":"function_call_output","call_id":"call-media","output":content}],"tools":[{"type":"function","name":"lookup","parameters":{"type":"object"}}]})
                            }
                            DownstreamProtocol::Anthropic => {
                                json!({"model":"public-model","max_tokens":64,"messages":[{"role":"assistant","content":[{"type":"tool_use","id":"call-media","name":"lookup","input":{}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"call-media","content":content}]}],"tools":[{"name":"lookup","input_schema":{"type":"object"}}]})
                            }
                            _ => unreachable!(),
                        };
                        payload["stream"] = json!(stream);
                        let result = assess(payload, source, target, stream);
                        if channel_type == ChannelType::Deepseek
                            && wire == UpstreamProtocol::Openai
                            && matches!(media, "text" | "image")
                        {
                            let failure = result.expect_err(
                                "thinking-tool history must not manufacture missing thoughts",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::UnsupportedReasoning
                            );
                        } else if wire == UpstreamProtocol::Gemini
                            || wire == UpstreamProtocol::Openai && media != "text"
                            || channel_type == ChannelType::Deepseek && media == "pdf"
                        {
                            let failure = result.expect_err(
                                "unrepresentable tool media or unsigned Gemini history must refuse",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                if wire == UpstreamProtocol::Gemini {
                                    TransformReasonCode::ThoughtSignatureRequired
                                } else {
                                    TransformReasonCode::UnsupportedContent
                                }
                            );
                        } else {
                            let positive = result.unwrap_or_else(|failure| {
                                panic!("{source:?}->{target:?}/{media}/{stream}: {failure:?}")
                            });
                            let output = match wire {
                                UpstreamProtocol::Openai => {
                                    &positive.value.payload()["messages"][1]["content"]
                                }
                                UpstreamProtocol::Responses => {
                                    &positive.value.payload()["input"][1]["output"]
                                }
                                UpstreamProtocol::Anthropic => {
                                    &positive.value.payload()["messages"][1]["content"][0]["content"]
                                }
                                UpstreamProtocol::Gemini => unreachable!(),
                            };
                            if media == "text" {
                                assert_eq!(output, "typed result");
                            } else if wire == UpstreamProtocol::Responses {
                                assert_eq!(
                                    output[0][if media == "image" {
                                        "image_url"
                                    } else {
                                        "file_url"
                                    }],
                                    if media == "image" {
                                        "data:image/png;base64,ZmFrZQ=="
                                    } else {
                                        "data:application/pdf;base64,ZmFrZQ=="
                                    }
                                );
                                if media == "pdf" {
                                    assert_eq!(output[0]["filename"], "fixture.pdf");
                                }
                            } else {
                                assert_eq!(output[0]["source"]["data"], "ZmFrZQ==");
                                assert_eq!(
                                    output[0]["source"]["media_type"],
                                    if media == "image" {
                                        "image/png"
                                    } else {
                                        "application/pdf"
                                    }
                                );
                                if media == "pdf" {
                                    assert_eq!(output[0]["title"], "fixture.pdf");
                                }
                                let mut patched = positive.value.payload().clone();
                                patched["messages"][1]["content"][0]["content"][0]["source"]["data"] =
                                    json!("not base64");
                                let before = patched.clone();
                                positive
                                    .value
                                    .validate_after_patch(&patched)
                                    .expect_err("post-Patch cannot corrupt nested typed media");
                                assert_eq!(patched, before);
                            }
                            positive
                                .value
                                .validate_after_patch(positive.value.payload())
                                .unwrap();
                        }
                        cells += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 12);
}

#[test]
fn all_generation_apis_check_schema_dialects_without_reinterpreting_ordinary_vocabulary_data() {
    let common = json!({"type":"object","properties":{
        "$schema":{"type":"string","default":{"$schema":42,"$vocabulary":{"PRIVATE_SCHEMA_MARKER":true}}},
        "$vocabulary":{"type":"number","minimum":0,"maximum":10}
    },"required":["$schema"],"additionalProperties":false});
    let mut fixtures = Vec::new();
    for dialect in [
        "https://json-schema.org/draft/2020-12/schema",
        "https://json-schema.org/draft/2019-09/schema",
        "http://json-schema.org/draft-07/schema#",
        "http://json-schema.org/draft-06/schema#",
        "http://json-schema.org/draft-04/schema#",
    ] {
        let mut schema = common.clone();
        schema["$schema"] = json!(dialect);
        fixtures.push((schema, false));
    }
    let mut ordinary = fixtures[0].0.clone();
    ordinary["$vocabulary"] = json!({"https://example.com/PRIVATE_SCHEMA_MARKER":true});
    fixtures.push((ordinary, false));
    let mut custom = common.clone();
    custom["$schema"] = json!("https://example.com/PRIVATE_SCHEMA_MARKER");
    fixtures.push((custom, true));
    let mut older = fixtures[2].0.clone();
    older["prefixItems"] = json!([{"type":"string"}]);
    fixtures.push((older, true));
    let mut malformed = common.clone();
    malformed["required"] = json!(42);
    fixtures.push((malformed, true));
    for vocabulary in [
        json!({"PRIVATE_SCHEMA_MARKER":{"required":"business"}}),
        json!(42),
    ] {
        let mut ordinary = fixtures[0].0.clone();
        ordinary["$vocabulary"] = vocabulary;
        fixtures.push((ordinary, false));
    }
    let mut cells = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            let wire = api.request_contract.wire_protocol();
            for source in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ] {
                for stream in [false, true] {
                    for (schema, unsupported) in &fixtures {
                        let mut payload = text_request(source);
                        if channel_type == ChannelType::Siliconflow {
                            match source {
                                DownstreamProtocol::Responses => {
                                    payload.as_object_mut().unwrap().remove("max_output_tokens");
                                }
                                DownstreamProtocol::Gemini => {
                                    payload["generationConfig"]
                                        .as_object_mut()
                                        .unwrap()
                                        .remove("maxOutputTokens");
                                }
                                _ => {}
                            }
                        }
                        match source {
                            DownstreamProtocol::Openai => {
                                payload["response_format"] = json!({"type":"json_schema","json_schema":{"name":"answer","schema":schema,"strict":true}})
                            }
                            DownstreamProtocol::Responses => {
                                payload["text"] = json!({"format":{"type":"json_schema","name":"answer","schema":schema,"strict":true}})
                            }
                            DownstreamProtocol::Anthropic => {
                                payload["output_config"] =
                                    json!({"format":{"type":"json_schema","schema":schema}})
                            }
                            DownstreamProtocol::Gemini => {
                                payload["generationConfig"]["responseMimeType"] =
                                    json!("application/json");
                                payload["generationConfig"]["responseJsonSchema"] = schema.clone();
                            }
                        }
                        if source != DownstreamProtocol::Gemini {
                            payload["stream"] = json!(stream);
                        }
                        let subset_target = wire == UpstreamProtocol::Gemini
                            && source != DownstreamProtocol::Gemini
                            || channel_type == ChannelType::Gemini
                                && wire == UpstreamProtocol::Openai;
                        let result = assess(payload, source, target, stream);
                        if channel_type == ChannelType::Siliconflow
                            && api.id == ChannelApiId::Messages
                        {
                            let failure = result.expect_err(
                                "SiliconFlow Messages has no structured output request control",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                        } else if channel_type == ChannelType::Deepseek
                            && wire != UpstreamProtocol::Responses
                        {
                            let failure = result.expect_err(
                                "this DeepSeek API has no declared JSON Schema output contract",
                            );
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                        } else if *unsupported && subset_target {
                            let failure = result.expect_err("unknown dialect or incompatible keyword semantics must not become lossless proof");
                            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
                            assert_eq!(
                                failure.reason_code,
                                TransformReasonCode::StrictSchemaConstraintNotPortable
                            );
                            assert_eq!(
                                failure.semantic_unit,
                                TransformSemanticUnit::StructuredOutput
                            );
                            assert!(!format!("{failure:?}").contains("PRIVATE_SCHEMA_MARKER"));
                        } else {
                            let positive = result.unwrap_or_else(|failure| {
                                panic!("{source:?}->{target:?}/{stream}/{unsupported}: {failure:?}")
                            });
                            let position = match wire {
                                UpstreamProtocol::Openai => "/response_format/json_schema/schema",
                                UpstreamProtocol::Responses => "/text/format/schema",
                                UpstreamProtocol::Anthropic => "/output_config/format/schema",
                                UpstreamProtocol::Gemini => "/generationConfig/responseJsonSchema",
                            };
                            assert_eq!(positive.value.payload().pointer(position), Some(schema));
                            positive
                                .value
                                .validate_after_patch(positive.value.payload())
                                .unwrap();
                            if subset_target {
                                let mut patched = positive.value.payload().clone();
                                *patched.pointer_mut(position).unwrap() = fixtures[6].0.clone();
                                let before = patched.clone();
                                let error = positive.value.validate_after_patch(&patched).expect_err("Patch cannot silently switch declared strict dialect authority");
                                assert!(!format!("{error:?}").contains("PRIVATE_SCHEMA_MARKER"));
                                assert_eq!(patched, before);
                            }
                        }
                        cells += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 88);
}

#[test]
fn generation_assessment_refuses_utility_undefined_api_and_missing_reliable_model() {
    for target in [
        ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Embeddings,
        },
        ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::CountTokens,
        },
        ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Responses,
        },
    ] {
        let failure = assess(
            text_request(DownstreamProtocol::Openai),
            DownstreamProtocol::Openai,
            target,
            false,
        )
        .unwrap_err();
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert!(!format!("{failure:?}").contains("PRIVATE_BODY_MARKER"));
    }
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    for model in ["", " "] {
        assert!(
            assess_generation_request(
                &crate::test_transform_context(),
                text_request(DownstreamProtocol::Openai),
                DownstreamProtocol::Openai,
                target,
                model,
                false,
                ChannelRequestPolicy::default(),
            )
            .is_err()
        );
    }
}

#[test]
fn assessment_applies_gemini_openai_rules_independently_of_the_chat_codec() {
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["vendor_extension"] = json!({"PRIVATE_BODY_MARKER":true});
    let openai = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let gemini = ChannelApiIdentity {
        channel_type: ChannelType::Gemini,
        api_id: ChannelApiId::OpenaiChat,
    };
    let result = assess(payload.clone(), DownstreamProtocol::Openai, openai, false).unwrap();
    assert_eq!(
        result.value.payload()["vendor_extension"],
        payload["vendor_extension"]
    );
    let failure = assess(payload, DownstreamProtocol::Openai, gemini, false).unwrap_err();
    assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
    assert!(!format!("{failure:?}").contains("PRIVATE_BODY_MARKER"));
    assert!(
        failure
            .summary
            .facts
            .iter()
            .any(|fact| fact.semantic_unit == TransformSemanticUnit::Model
                && fact.reason_code == TransformReasonCode::PolicyOverride)
    );
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["logit_bias"] = json!({"42":1});
    assert!(assess(payload.clone(), DownstreamProtocol::Openai, openai, false).is_ok());
    assert!(assess(payload, DownstreamProtocol::Openai, gemini, false).is_err());
}

#[test]
fn supply_and_explicit_usage_override_have_distinct_diagnostics_and_loss_levels() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["stream"] = json!(true);
    let supplied = assess(payload.clone(), DownstreamProtocol::Openai, target, true).unwrap();
    assert_eq!(
        supplied.value.payload()["stream_options"]["include_usage"],
        true
    );
    assert_eq!(supplied.value.loss_level(), GenerationLossLevel::Lossless);
    assert!(
        supplied
            .value
            .retained_parameter_actions()
            .contains(&GenerationParameterAction::Supply)
    );
    payload["stream_options"] = json!({"include_usage":false});
    let overridden = assess(payload, DownstreamProtocol::Openai, target, true).unwrap();
    assert_eq!(
        overridden.value.loss_level(),
        GenerationLossLevel::ControlledMinor
    );
    assert!(
        overridden
            .summary
            .facts
            .iter()
            .any(|fact| fact.semantic_unit == TransformSemanticUnit::Usage
                && fact.reason_code == TransformReasonCode::PolicyOverride)
    );
    assert!(
        overridden
            .value
            .retained_parameter_actions()
            .contains(&GenerationParameterAction::ExplicitOverride)
    );
}

#[test]
fn required_anthropic_token_limit_has_a_code_default_but_explicit_values_are_not_replaced() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::AnthropicCompatible,
        api_id: ChannelApiId::Messages,
    };
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload.as_object_mut().unwrap().remove("max_tokens");
    let supplied = assess(payload.clone(), DownstreamProtocol::Openai, target, false).unwrap();
    assert_eq!(supplied.value.payload()["max_tokens"], 4096);
    assert!(
        supplied
            .summary
            .facts
            .iter()
            .any(|fact| fact.phase == TransformPhase::RequestEncode
                && fact.semantic_unit == TransformSemanticUnit::RequestEnvelope
                && fact.action == TransformAction::Synthesize
                && fact.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens)
    );
    let native = supplied
        .summary
        .collector(crate::TransformSide::Request)
        .clone()
        .finish();
    let default = native
        .diagnostic
        .events
        .iter()
        .find(|event| event.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens)
        .unwrap();
    assert_eq!(default.parameters.default_max_tokens, Some(4096));
    assert_eq!(default.occurrence_count.get(), 1);
    payload["max_tokens"] = json!(17);
    let explicit = assess(payload, DownstreamProtocol::Openai, target, false).unwrap();
    assert_eq!(explicit.value.payload()["max_tokens"], 17);
    assert!(
        !explicit
            .summary
            .facts
            .iter()
            .any(|fact| fact.phase == TransformPhase::RequestEncode
                && fact.semantic_unit == TransformSemanticUnit::RequestEnvelope
                && fact.action == TransformAction::Synthesize)
    );
}

#[test]
fn declared_top_k_loss_is_ranked_below_lossless_and_critical_tool_strict_is_refused() {
    let source = DownstreamProtocol::Anthropic;
    let mut payload = text_request(source);
    payload["top_k"] = json!(10);
    let openai = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let anthropic = ChannelApiIdentity {
        channel_type: ChannelType::Anthropic,
        api_id: ChannelApiId::Messages,
    };
    let minor = assess(payload.clone(), source, openai, false).unwrap();
    let lossless = assess(payload, source, anthropic, false).unwrap();
    assert!(lossless.value.loss_level() < minor.value.loss_level());
    assert!(
        minor
            .value
            .retained_parameter_actions()
            .contains(&GenerationParameterAction::ControlledLoss)
    );
    assert!(
        minor
            .summary
            .facts
            .iter()
            .any(|fact| fact.reason_code == TransformReasonCode::UnsupportedTopK)
    );
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["tools"] = json!([{"type":"function","function":{"name":"lookup","parameters":{"type":"object"},"strict":true}}]);
    let gemini = ChannelApiIdentity {
        channel_type: ChannelType::Gemini,
        api_id: ChannelApiId::GenerateContent,
    };
    assert!(assess(payload.clone(), DownstreamProtocol::Openai, openai, false).is_ok());
    assert!(assess(payload, DownstreamProtocol::Openai, gemini, false).is_err());
}

#[test]
fn explicit_stream_mode_conflicts_are_refused_before_normalization() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
    ] {
        let mut payload = text_request(source);
        payload["stream"] = json!(false);
        let target = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        };
        let failure = assess(payload, source, target, true).unwrap_err();
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
    }
}

#[test]
fn loss_classification_uses_complete_counts_when_retained_diagnostics_are_truncated() {
    let items: Vec<Value> = (0..40)
        .map(|_| json!({"type":"function_call","name":"lookup","arguments":"{}"}))
        .collect();
    let payload = json!({"model":"public-model","input":items,
        "reasoning":{"effort":"high","summary":"auto"}});
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let result = assess(payload, DownstreamProtocol::Responses, target, false).unwrap();
    assert!(result.summary.dropped_diagnostic_count > 0);
    assert_eq!(
        result.value.omitted_diagnostic_count(),
        result.summary.dropped_diagnostic_count
    );
    assert!(
        result
            .summary
            .outcome_counts
            .get(&TransformOutcomeKind::ControlledLossMinor)
            .copied()
            .unwrap_or(0)
            > 0
    );
    assert_eq!(
        result.value.loss_level(),
        GenerationLossLevel::ControlledMinor
    );
    assert!(result.value.retained_parameter_actions().len() <= 6);
}

#[test]
fn gateway_model_mapping_cannot_hide_an_invalid_explicit_public_model() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    for invalid in [
        json!(42),
        json!({"PRIVATE_BODY_MARKER":true}),
        Value::Null,
        json!(""),
        json!(" "),
    ] {
        let mut payload = text_request(DownstreamProtocol::Openai);
        payload["model"] = invalid;
        let failure = assess(payload, DownstreamProtocol::Openai, target, false).unwrap_err();
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(failure.semantic_unit, TransformSemanticUnit::Model);
        assert!(!format!("{failure:?}").contains("PRIVATE_BODY_MARKER"));
    }
}

#[test]
fn post_patch_validation_is_read_only_and_preserves_the_frozen_model_stream_and_api() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::Responses,
    };
    let mut input = text_request(DownstreamProtocol::Openai);
    input["stream"] = json!(true);
    let assessment = assess(input, DownstreamProtocol::Openai, target, true)
        .unwrap()
        .value;
    let original = assessment.payload().clone();
    let mut allowed = original.clone();
    allowed["temperature"] = json!(0.5);
    assert!(assessment.validate_after_patch(&allowed).is_ok());
    for (field, value, path) in [
        ("model", json!("PRIVATE_BODY_MARKER"), "/model"),
        ("stream", json!(false), "/stream"),
        ("temperature", json!(9), "/temperature"),
        ("store", json!(true), "/store"),
    ] {
        let mut patched = original.clone();
        patched[field] = value;
        let before = patched.clone();
        let failure = assessment.validate_after_patch(&patched).unwrap_err();
        assert_eq!(failure.path, path);
        assert_eq!(patched, before);
        assert_eq!(assessment.payload(), &original);
        assert_eq!(assessment.target_api(), target);
        assert!(!failure.to_string().contains("PRIVATE_BODY_MARKER"));
    }
}

#[test]
fn deepseek_max_thinking_and_explicit_modes_are_independent_of_gateway_public_names() {
    for (source, api, path) in [
        (
            DownstreamProtocol::Openai,
            ChannelApiId::ChatCompletions,
            "/reasoning_effort",
        ),
        (
            DownstreamProtocol::Responses,
            ChannelApiId::Responses,
            "/reasoning/effort",
        ),
        (
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
            "/output_config/effort",
        ),
    ] {
        for stream in [false, true] {
            let mut request = text_request(source);
            request["stream"] = json!(stream);
            match source {
                DownstreamProtocol::Openai => request["reasoning_effort"] = json!("max"),
                DownstreamProtocol::Responses => request["reasoning"] = json!({"effort":"max"}),
                DownstreamProtocol::Anthropic => request["output_config"] = json!({"effort":"max"}),
                _ => unreachable!(),
            }
            let result = assess(
                request,
                source,
                ChannelApiIdentity {
                    channel_type: ChannelType::Deepseek,
                    api_id: api,
                },
                stream,
            )
            .unwrap();
            assert_eq!(result.value.payload().pointer(path), Some(&json!("max")));
            assert_eq!(result.value.payload()["model"], "upstream-model");
            assert_eq!(result.value.payload()["stream"], stream);
        }
    }
}

#[test]
fn deepseek_ignored_sampling_is_recorded_and_cannot_be_reintroduced_by_patch() {
    let mut request = text_request(DownstreamProtocol::Openai);
    request["temperature"] = json!(0.3);
    request["top_p"] = json!(0.2);
    request["presence_penalty"] = json!(0.5);
    let result = assess(
        request,
        DownstreamProtocol::Openai,
        ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: ChannelApiId::ChatCompletions,
        },
        false,
    )
    .unwrap();
    assert_eq!(
        result.value.loss_level(),
        GenerationLossLevel::ControlledMinor
    );
    assert_eq!(result.value.payload()["top_p"], json!(0.95));
    for field in ["temperature", "presence_penalty"] {
        assert!(result.value.payload().get(field).is_none());
        let mut patched = result.value.payload().clone();
        patched[field] = json!(0.2);
        assert!(result.value.validate_after_patch(&patched).is_err());
    }
    let mut patched = result.value.payload().clone();
    patched["top_p"] = json!(0.2);
    assert!(result.value.validate_after_patch(&patched).is_err());
    let mut invalid = text_request(DownstreamProtocol::Openai);
    invalid["presence_penalty"] = json!({"opaque":"not a numeric control"});
    assert!(
        assess(
            invalid,
            DownstreamProtocol::Openai,
            ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::ChatCompletions
            },
            false
        )
        .is_err()
    );
}

#[test]
fn deepseek_cross_wire_thinking_preserves_unspecified_effort_and_explicit_max() {
    let targets = [
        (ChannelApiId::ChatCompletions, "/reasoning_effort"),
        (ChannelApiId::Responses, "/reasoning/effort"),
        (ChannelApiId::Messages, "/output_config/effort"),
    ];
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
    ] {
        for (api_id, effort_path) in targets {
            for stream in [false, true] {
                for mode in [None, Some("enabled"), Some("disabled")] {
                    if source == DownstreamProtocol::Responses && mode.is_some() {
                        continue;
                    }
                    let mut request = text_request(source);
                    request["stream"] = json!(stream);
                    if let Some(mode) = mode {
                        request["thinking"] = json!({"type":mode});
                    }
                    let target = ChannelApiIdentity {
                        channel_type: ChannelType::Deepseek,
                        api_id,
                    };
                    let result =
                        assess(request.clone(), source, target, stream).unwrap_or_else(|error| {
                            panic!("unspecified {source:?}/{api_id:?}/{mode:?}/{stream}: {error:?}")
                        });
                    let expected_effort = (mode == Some("disabled")
                        && api_id == ChannelApiId::Responses)
                        .then(|| json!("none"));
                    assert_eq!(
                        result.value.payload().pointer(effort_path),
                        expected_effort.as_ref()
                    );
                    if api_id != ChannelApiId::Responses {
                        assert_eq!(
                            result
                                .value
                                .payload()
                                .pointer("/thinking/type")
                                .and_then(Value::as_str),
                            mode
                        );
                    }
                    result
                        .value
                        .validate_after_patch(result.value.payload())
                        .unwrap();
                    if api_id == ChannelApiId::Messages {
                        let mut patched = result.value.payload().clone();
                        patched["thinking"] = json!({"type":"adaptive"});
                        assert!(result.value.validate_after_patch(&patched).is_err());
                    }
                    if mode == Some("disabled") {
                        continue;
                    }
                    match source {
                        DownstreamProtocol::Openai => request["reasoning_effort"] = json!("max"),
                        DownstreamProtocol::Responses => {
                            request["reasoning"] = json!({"effort":"max"})
                        }
                        DownstreamProtocol::Anthropic => {
                            request["output_config"] = json!({"effort":"max"})
                        }
                        _ => unreachable!(),
                    }
                    let explicit = assess(request, source, target, stream).unwrap();
                    assert_eq!(
                        explicit.value.payload().pointer(effort_path),
                        Some(&json!("max"))
                    );
                }
            }
        }
    }
}

#[test]
fn deepseek_rejects_conflicting_thinking_and_budget_requirements_before_conversion() {
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let target = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        for source in [DownstreamProtocol::Openai, DownstreamProtocol::Anthropic] {
            let mut request = text_request(source);
            request["thinking"] = json!({"type":"disabled"});
            if source == DownstreamProtocol::Openai {
                request["reasoning_effort"] = json!("max");
            } else {
                request["output_config"] = json!({"effort":"max"});
            }
            assert_eq!(
                assess(request, source, target, false).unwrap_err().origin,
                TransformFailureOrigin::DownstreamInput
            );
        }
        let mut budget = text_request(DownstreamProtocol::Anthropic);
        budget["thinking"] = json!({"type":"enabled","budget_tokens":1024});
        let failure = assess(budget, DownstreamProtocol::Anthropic, target, false).unwrap_err();
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
    }
}

#[test]
fn deepseek_nested_tool_images_preserve_ids_and_reject_document_or_corrupt_patch() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };
    let request = json!({
        "model":"public-model","max_tokens":64,
        "tools":[{"name":"lookup","input_schema":{"type":"object","properties":{"document":{"const":{"type":"document","source":"business data"}}}}}],
        "messages":[
            {"role":"assistant","content":[{"type":"thinking","thinking":"Look up the image"},{"type":"tool_use","id":"call-img","name":"lookup","input":{"type":"document","source":"opaque business argument"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"call-img","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}}]}]}
        ]
    });
    let result = assess(
        request.clone(),
        DownstreamProtocol::Anthropic,
        target,
        false,
    )
    .unwrap();
    assert_eq!(result.value.payload()["messages"], request["messages"]);
    assert_eq!(result.value.payload()["tools"], request["tools"]);
    for (path, value) in [
        (
            "/messages/1/content/0/content/0/source/data",
            json!("not base64"),
        ),
        ("/messages/1/content/0/tool_use_id", json!("different-call")),
        ("/messages/1/content/0/content/0/type", json!("document")),
    ] {
        let mut patched = result.value.payload().clone();
        *patched.pointer_mut(path).unwrap() = value;
        let before = patched.clone();
        assert!(
            result.value.validate_after_patch(&patched).is_err(),
            "{path}"
        );
        assert_eq!(patched, before);
    }
}

#[test]
fn deepseek_ignored_numeric_controls_are_validated_before_any_drop() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
    ] {
        for api_id in [
            ChannelApiId::ChatCompletions,
            ChannelApiId::Responses,
            ChannelApiId::Messages,
        ] {
            for (field, invalid) in [
                ("temperature", json!("hot")),
                ("temperature", json!(3)),
                ("top_p", json!(2)),
            ] {
                let mut request = text_request(source);
                request[field] = invalid;
                let failure = assess(
                    request,
                    source,
                    ChannelApiIdentity {
                        channel_type: ChannelType::Deepseek,
                        api_id,
                    },
                    false,
                )
                .unwrap_err();
                assert_eq!(
                    failure.origin,
                    TransformFailureOrigin::DownstreamInput,
                    "{source:?}/{api_id:?}/{field}"
                );
                assert_eq!(
                    failure.reason_code,
                    TransformReasonCode::InvalidProtocolShape
                );
            }
        }
    }
}

#[test]
fn deepseek_plain_thought_history_uses_responses_content_without_fabricating_summary() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
    ] {
        let mut request = text_request(source);
        match source {
            DownstreamProtocol::Openai => {
                request["messages"] = json!([
                {"role":"assistant","reasoning_content":"plain thought","content":"first answer"},
                {"role":"user","content":"next turn"}])
            }
            DownstreamProtocol::Responses => {
                request["input"] = json!([
                {"type":"reasoning","id":"rs-history","content":[{"type":"reasoning_text","text":"plain thought"}],"summary":[]},
                {"type":"message","role":"assistant","content":"first answer"},
                {"type":"message","role":"user","content":"next turn"}])
            }
            DownstreamProtocol::Anthropic => {
                request["messages"] = json!([
                {"role":"assistant","content":[{"type":"thinking","thinking":"plain thought"},{"type":"text","text":"first answer"}]},
                {"role":"user","content":"next turn"}])
            }
            _ => unreachable!(),
        }
        let result = assess(request, source, target, false)
            .unwrap_or_else(|failure| panic!("{source:?}: {failure:?}"));
        let thought = result.value.payload()["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["type"] == "reasoning")
            .unwrap_or_else(|| {
                panic!("missing thought for {source:?}: {}", result.value.payload())
            });
        assert_eq!(
            thought["content"],
            json!([{"type":"reasoning_text","text":"plain thought"}])
        );
        assert!(
            thought
                .get("summary")
                .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
        );
        assert!(thought.get("encrypted_content").is_none_or(Value::is_null));
        result
            .value
            .validate_after_patch(result.value.payload())
            .unwrap();
        let mut patched = result.value.payload().clone();
        let thought = patched["input"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|item| item["type"] == "reasoning")
            .unwrap();
        thought["encrypted_content"] = json!("opaque ciphertext");
        assert_eq!(
            result.value.validate_after_patch(&patched).is_ok(),
            source == DownstreamProtocol::Responses
        );
    }
}

#[test]
fn deepseek_native_responses_round_trips_full_reasoning_history_but_does_not_relabel_it() {
    let input = json!([
        {"role":"user","content":[{"type":"input_text","text":"Remember CYDER-314. Reply ACK."}]},
        {"type":"reasoning","id":"rs-history","status":"completed","summary":[],
         "content":[{"type":"reasoning_text","text":"Remember the code."}],"encrypted_content":"native-history-0"},
        {"type":"message","id":"msg-history","status":"completed","phase":"final_answer","role":"assistant",
         "content":[{"type":"output_text","text":"ACK","annotations":[],"logprobs":[]}]},
        {"role":"user","content":[{"type":"input_text","text":"What was the code?"}]}
    ]);
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    for stream in [false, true] {
        let request =
            json!({"model":"public","input":input,"stream":stream,"max_output_tokens":2048});
        let assessed = assess(
            request.clone(),
            DownstreamProtocol::Responses,
            target,
            stream,
        )
        .unwrap();
        assert_eq!(assessed.value.payload()["input"], input);
        assessed
            .value
            .validate_after_patch(assessed.value.payload())
            .unwrap();
        for api_id in [ChannelApiId::ChatCompletions, ChannelApiId::Messages] {
            assert!(
                assess(
                    request.clone(),
                    DownstreamProtocol::Responses,
                    ChannelApiIdentity { api_id, ..target },
                    stream
                )
                .is_err()
            );
        }
        let mut malformed = request;
        malformed["input"][1]["encrypted_content"] = json!(42);
        let failure = assess(malformed, DownstreamProtocol::Responses, target, stream).unwrap_err();
        assert_eq!(
            failure.request_validation.unwrap().path,
            "/input/*/encrypted_content"
        );
    }
}

#[test]
fn deepseek_plain_thought_source_profile_does_not_accept_or_invent_opaque_signatures() {
    let mut request = text_request(DownstreamProtocol::Anthropic);
    request["messages"] = json!([{"role":"assistant","content":[{"type":"thinking","thinking":"plain thought","signature":"opaque signature"},{"type":"text","text":"answer"}]},{"role":"user","content":"next"}]);
    let failure = assess(
        request.clone(),
        DownstreamProtocol::Anthropic,
        ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: ChannelApiId::Responses,
        },
        false,
    )
    .unwrap_err();
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::UnsupportedReasoning
    );
    let native = assess(
        request.clone(),
        DownstreamProtocol::Anthropic,
        ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: ChannelApiId::Messages,
        },
        false,
    )
    .unwrap();
    assert_eq!(native.value.payload()["messages"], request["messages"]);
    request["messages"][0]["content"][0]
        .as_object_mut()
        .unwrap()
        .remove("signature");
    assert!(
        assess(
            request,
            DownstreamProtocol::Anthropic,
            ChannelApiIdentity {
                channel_type: ChannelType::ResponsesCompatible,
                api_id: ChannelApiId::Responses
            },
            false
        )
        .is_err(),
        "the generic source profile keeps its existing closed history boundary"
    );
}

#[test]
fn deepseek_explicit_user_is_preserved_across_all_three_target_contracts() {
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
    ] {
        for (api_id, path) in [
            (ChannelApiId::ChatCompletions, "/user_id"),
            (ChannelApiId::Responses, "/user"),
            (ChannelApiId::Messages, "/metadata/user_id"),
        ] {
            for stream in [false, true] {
                let mut request = text_request(source);
                request["stream"] = json!(stream);
                match source {
                    DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                        request["user"] = json!("caller_123")
                    }
                    DownstreamProtocol::Anthropic => {
                        request["metadata"] = json!({"user_id":"caller_123"})
                    }
                    _ => unreachable!(),
                }
                let target = ChannelApiIdentity {
                    channel_type: ChannelType::Deepseek,
                    api_id,
                };
                let result = assess(request, source, target, stream).unwrap_or_else(|failure| {
                    panic!("{source:?}/{api_id:?}/{stream}: {failure:?}")
                });
                assert_eq!(
                    result.value.payload().pointer(path),
                    Some(&json!("caller_123"))
                );
                assert_eq!(result.value.loss_level(), GenerationLossLevel::Lossless);
                let mut patched = result.value.payload().clone();
                *patched.pointer_mut(path).unwrap() = json!("invalid user@email.example");
                assert!(result.value.validate_after_patch(&patched).is_err());
                let mut baseline = text_request(source);
                baseline["stream"] = json!(stream);
                let baseline = assess(baseline, source, target, stream).unwrap();
                assert!(
                    baseline.value.payload().pointer(path).is_none(),
                    "no user identity may be manufactured"
                );
            }
        }
    }
    let mut ambiguous = text_request(DownstreamProtocol::Openai);
    ambiguous["user"] = json!("one");
    ambiguous["user_id"] = json!("another");
    assert_eq!(
        assess(
            ambiguous,
            DownstreamProtocol::Openai,
            ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::ChatCompletions
            },
            false
        )
        .unwrap_err()
        .origin,
        TransformFailureOrigin::DownstreamInput
    );
}

#[test]
fn deepseek_anthropic_ignored_hints_have_diagnostics_without_cleaning_business_json() {
    let request = json!({"model":"public-model","max_tokens":128,
        "metadata":{"user_id":"caller_123","client_tag":"ordinary metadata"},
        "system":[{"type":"text","text":"system","cache_control":{"type":"ephemeral","ttl":"5m"}}],
        "tools":[{"name":"lookup","input_schema":{"type":"object","properties":{"cache_control":{"const":{"type":"private-business-value"}},"citations":{"const":[42]}}},"cache_control":{"type":"ephemeral"}}],
        "messages":[{"role":"user","content":[{"type":"text","text":"question","cache_control":{"type":"ephemeral"},"citations":[{"type":"char_location","document_index":0,"start_char_index":0,"end_char_index":1,"cited_text":"q"}]}]}]
    });
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let result = assess(
            request.clone(),
            DownstreamProtocol::Anthropic,
            ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id,
            },
            false,
        )
        .unwrap();
        assert_eq!(
            result.value.loss_level(),
            GenerationLossLevel::ControlledMinor
        );
        assert_eq!(
            result.summary.action_counts.get(&TransformAction::Drop),
            Some(&5)
        );
        let schema = match api_id {
            ChannelApiId::ChatCompletions => {
                &result.value.payload()["tools"][0]["function"]["parameters"]
            }
            ChannelApiId::Responses => &result.value.payload()["tools"][0]["parameters"],
            ChannelApiId::Messages => &result.value.payload()["tools"][0]["input_schema"],
            _ => unreachable!(),
        };
        assert_eq!(schema, &request["tools"][0]["input_schema"]);
        if api_id == ChannelApiId::Messages {
            let mut patched = result.value.payload().clone();
            patched["tools"][0]["cache_control"] = json!({"type":"ephemeral"});
            assert!(result.value.validate_after_patch(&patched).is_err());
        }
    }
    let mut invalid = request.clone();
    invalid["messages"][0]["content"][0]["cache_control"] = json!({"type":"future-private-policy"});
    assert_eq!(
        assess(
            invalid,
            DownstreamProtocol::Anthropic,
            ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::Messages
            },
            false
        )
        .unwrap_err()
        .origin,
        TransformFailureOrigin::DownstreamInput
    );
}

#[test]
fn deepseek_messages_accepts_only_the_registered_anthropic_web_search_tool_shape() {
    let request = json!({
        "model":"public-model",
        "max_tokens":4096,
        "messages":[{"role":"user","content":[{"type":"text","text":"search"}]}],
        "tools":[{"type":"web_search_20250305","name":"web_search","max_uses":5}]
    });
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Messages,
    };

    let accepted = assess(
        request.clone(),
        DownstreamProtocol::Anthropic,
        target,
        false,
    )
    .expect("DeepSeek Messages supports its native Anthropic web-search tool");
    assert_eq!(accepted.value.loss_level(), GenerationLossLevel::Lossless);
    assert_eq!(accepted.value.payload()["tools"], request["tools"]);

    for tool in [
        json!({"type":"future_server_tool","name":"web_search","max_uses":5}),
        json!({"type":"web_search_20250305","name":"web_search","max_uses":0}),
        json!({"type":"web_search_20250305","name":"web_search","max_uses":5,"future":true}),
    ] {
        let mut invalid = request.clone();
        invalid["tools"] = json!([tool]);
        let failure = assess(invalid, DownstreamProtocol::Anthropic, target, false)
            .expect_err("unknown or malformed server tools must stay fail-closed");
        assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::InvalidProtocolShape
        );
    }
}

#[test]
fn deepseek_responses_verbosity_drop_survives_later_refusal_and_cannot_be_patched_back() {
    let mut request = text_request(DownstreamProtocol::Responses);
    request["text"] = json!({"format":{"type":"text"},"verbosity":"low"});
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let result = assess(
            request.clone(),
            DownstreamProtocol::Responses,
            ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id,
            },
            false,
        )
        .unwrap();
        assert!(
            result
                .summary
                .facts
                .iter()
                .any(|fact| fact.action == TransformAction::Drop
                    && fact.semantic_unit == TransformSemanticUnit::Metadata)
        );
        if api_id == ChannelApiId::Responses {
            let mut patched = result.value.payload().clone();
            patched["text"]["verbosity"] = json!("high");
            assert!(result.value.validate_after_patch(&patched).is_err());
        }
    }
    request["unmapped_control"] = json!("private marker");
    let failure = assess(
        request,
        DownstreamProtocol::Responses,
        ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: ChannelApiId::ChatCompletions,
        },
        false,
    )
    .unwrap_err();
    assert!(
        failure
            .summary
            .facts
            .iter()
            .any(|fact| fact.action == TransformAction::Drop)
    );
}

#[test]
fn deepseek_chat_checks_missing_reasoning_in_the_current_turn_and_preserves_history() {
    let request = json!({"model":"public-model","tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object"}}}],
    "messages":[
        {"role":"assistant","content":"previous answer","reasoning_content":"previous thought"},
        {"role":"user","content":"next question"},
        {"role":"assistant","content":null,"reasoning_content":"call both tools","tool_calls":[
            {"id":"call-one","type":"function","function":{"name":"lookup","arguments":"{\"type\":\"document\",\"thinking\":{\"budget_tokens\":-1}}"}},
            {"id":"call-two","type":"function","function":{"name":"lookup","arguments":"{}"}}]},
        {"role":"tool","tool_call_id":"call-one","content":"one"},
        {"role":"tool","tool_call_id":"call-two","content":"two"},
        {"role":"assistant","content":"final answer"},
        {"role":"user","content":"follow-up"}
    ]});
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    for stream in [false, true] {
        let mut request = request.clone();
        request["stream"] = json!(stream);
        let result = assess(request.clone(), DownstreamProtocol::Openai, target, stream).unwrap();
        assert_eq!(result.value.payload()["messages"], request["messages"]);
        let mut with_null = request.clone();
        with_null["messages"][5]["reasoning_content"] = Value::Null;
        let with_null = assess(with_null, DownstreamProtocol::Openai, target, stream).unwrap();
        assert_eq!(
            with_null
                .value
                .payload()
                .pointer("/messages/5/reasoning_content"),
            Some(&Value::Null)
        );
        let mut malformed = request.clone();
        malformed["messages"][5]["reasoning_content"] = json!(123);
        let error = assess(malformed, DownstreamProtocol::Openai, target, stream).unwrap_err();
        assert_eq!(
            error.request_validation.unwrap().path,
            "/messages/*/reasoning_content"
        );

        let mut historical = request.clone();
        historical["messages"][2]
            .as_object_mut()
            .unwrap()
            .remove("reasoning_content");
        let replay = assess(
            historical.clone(),
            DownstreamProtocol::Openai,
            target,
            stream,
        )
        .unwrap();
        assert_eq!(replay.value.payload()["messages"], historical["messages"]);

        let mut current = historical;
        current["messages"].as_array_mut().unwrap().truncate(5);
        let failure =
            assess(current.clone(), DownstreamProtocol::Openai, target, stream).unwrap_err();
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
        let mut no_tools = current.clone();
        no_tools.as_object_mut().unwrap().remove("tools");
        assert_eq!(
            assess(no_tools, DownstreamProtocol::Openai, target, stream)
                .unwrap_err()
                .reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
        let mut current_plain_reply = request.clone();
        current_plain_reply["messages"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert_eq!(
            assess(
                current_plain_reply,
                DownstreamProtocol::Openai,
                target,
                stream
            )
            .unwrap_err()
            .reason_code,
            TransformReasonCode::UnsupportedReasoning
        );
        for marked_id in [
            "call_00_ET_abcdefghijklmnopqrst0369",
            "call00ETabcdefghijklmnopqrst0369",
        ] {
            let mut empty_thinking = current.clone();
            empty_thinking["messages"][2]["tool_calls"][0]["id"] = json!(marked_id);
            empty_thinking["messages"][3]["tool_call_id"] = json!(marked_id);
            let replay = assess(
                empty_thinking.clone(),
                DownstreamProtocol::Openai,
                target,
                stream,
            )
            .unwrap();
            assert_eq!(
                replay.value.payload()["messages"],
                empty_thinking["messages"]
            );
        }

        let mut patched = result.value.payload().clone();
        patched["messages"][2]
            .as_object_mut()
            .unwrap()
            .remove("reasoning_content");
        result.value.validate_after_patch(&patched).unwrap();
        patched["messages"].as_array_mut().unwrap().truncate(5);
        assert_eq!(
            result
                .value
                .validate_after_patch(&patched)
                .unwrap_err()
                .path,
            "/messages/*/reasoning_content"
        );

        for (path, value) in [
            ("/messages/4/tool_call_id", json!("not-a-call")),
            ("/messages/4/tool_call_id", json!("call-one")),
            ("/messages/2/tool_calls/1/id", json!("call-one")),
        ] {
            let mut patched = result.value.payload().clone();
            *patched.pointer_mut(path).unwrap() = value;
            assert!(
                result.value.validate_after_patch(&patched).is_err(),
                "{path}"
            );
        }
        let mut disabled = request;
        disabled["thinking"] = json!({"type":"disabled"});
        for message in disabled["messages"].as_array_mut().unwrap() {
            message.as_object_mut().unwrap().remove("reasoning_content");
        }
        assert!(
            assess(disabled, DownstreamProtocol::Openai, target, stream).is_ok(),
            "explicitly disabled thinking needs no invented history"
        );
    }
}

#[test]
fn deepseek_optional_function_parameters_and_patch_control_shapes_are_explicit() {
    for source in [DownstreamProtocol::Openai, DownstreamProtocol::Responses] {
        for api_id in [
            ChannelApiId::ChatCompletions,
            ChannelApiId::Responses,
            ChannelApiId::Messages,
        ] {
            let mut request = text_request(source);
            request["tools"] = if source == DownstreamProtocol::Openai {
                json!([{"type":"function","function":{"name":"clock"}}])
            } else {
                json!([{"type":"function","name":"clock"}])
            };
            let result = assess(
                request,
                source,
                ChannelApiIdentity {
                    channel_type: ChannelType::Deepseek,
                    api_id,
                },
                false,
            )
            .unwrap();
            let parameters = match api_id {
                ChannelApiId::ChatCompletions => "/tools/0/function/parameters",
                ChannelApiId::Responses => "/tools/0/parameters",
                ChannelApiId::Messages => "/tools/0/input_schema",
                _ => unreachable!(),
            };
            let same = crate::protocols_share_wire_format(
                source,
                result.value.target_contract().wire_protocol(),
            );
            if same {
                assert!(result.value.payload().pointer(parameters).is_none());
            } else {
                assert_eq!(
                    result.value.payload().pointer(parameters),
                    Some(&json!({"type":"object","properties":{}}))
                );
            }
            let mut patched = result.value.payload().clone();
            let strict = if api_id == ChannelApiId::ChatCompletions {
                &mut patched["tools"][0]["function"]["strict"]
            } else {
                &mut patched["tools"][0]["strict"]
            };
            *strict = json!("true");
            assert_eq!(
                result
                    .value
                    .validate_after_patch(&patched)
                    .unwrap_err()
                    .path,
                "/tools/*/strict"
            );
            if api_id == ChannelApiId::ChatCompletions {
                let mut patched = result.value.payload().clone();
                patched["stream_options"] = json!({"include_usage":true});
                assert_eq!(
                    result
                        .value
                        .validate_after_patch(&patched)
                        .unwrap_err()
                        .path,
                    "/stream_options"
                );
            }
            if api_id == ChannelApiId::Messages {
                let mut patched = result.value.payload().clone();
                patched["output_config"] = json!(false);
                assert_eq!(
                    result
                        .value
                        .validate_after_patch(&patched)
                        .unwrap_err()
                        .path,
                    "/output_config"
                );
            }
        }
    }
}

#[test]
fn deepseek_native_apply_patch_preserves_text_images_and_matches_historical_call_types() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let request = json!({"model":"public-model","tools":[{"type":"custom","name":"apply_patch","format":{"type":"text"}}],
    "input":[
        {"role":"user","content":"edit the file"},
        {"type":"custom_tool_call","id":"ct-1","call_id":"call-patch","name":"apply_patch","input":"*** Begin Patch\n*** Add File: test.txt\n+hello\n*** End Patch"},
        {"type":"custom_tool_call_output","call_id":"call-patch","output":[{"type":"text","text":"done"},{"type":"input_image","image_url":"data:image/png;base64,ZmFrZQ=="}]}
    ]});
    for stream in [false, true] {
        let mut request = request.clone();
        request["stream"] = json!(stream);
        let result = assess(
            request.clone(),
            DownstreamProtocol::Responses,
            target,
            stream,
        )
        .unwrap();
        assert_eq!(result.value.payload()["input"], request["input"]);
        assert_eq!(result.value.payload()["tools"], request["tools"]);
        for (path, value) in [
            ("/input/2/call_id", json!("another")),
            ("/input/2/type", json!("function_call_output")),
            ("/input/1/name", json!("arbitrary_custom_tool")),
            ("/input/1/input", json!({"must_not_be_stringified":true})),
            ("/input/2/output/1/image_url", json!("file:///private.png")),
            (
                "/tools/0/format",
                json!({"type":"grammar","definition":"strict syntax"}),
            ),
        ] {
            let mut patched = result.value.payload().clone();
            *patched.pointer_mut(path).unwrap() = value;
            let before = patched.clone();
            assert!(
                result.value.validate_after_patch(&patched).is_err(),
                "{path}"
            );
            assert_eq!(patched, before);
        }
        let mut duplicate = result.value.payload().clone();
        let repeated = duplicate["input"][2].clone();
        duplicate["input"].as_array_mut().unwrap().push(repeated);
        assert!(result.value.validate_after_patch(&duplicate).is_err());
        let mut missing = result.value.payload().clone();
        missing["input"].as_array_mut().unwrap().pop();
        assert!(result.value.validate_after_patch(&missing).is_err());
        let mut unknown = result.value.payload().clone();
        unknown["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"future_item","data":{"type":"business"}}));
        assert!(result.value.validate_after_patch(&unknown).is_err());
    }
}

#[test]
fn deepseek_preserves_native_root_extensions_and_rejects_unmapped_cross_protocol_controls() {
    for (source, native_api, cross_api) in [
        (
            DownstreamProtocol::Openai,
            ChannelApiId::ChatCompletions,
            ChannelApiId::Responses,
        ),
        (
            DownstreamProtocol::Responses,
            ChannelApiId::Responses,
            ChannelApiId::Messages,
        ),
        (
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
            ChannelApiId::ChatCompletions,
        ),
    ] {
        let mut request = text_request(source);
        request["vendor_extension"] = json!({"private":"opaque"});
        let target = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: native_api,
        };
        let result = assess(request.clone(), source, target, false).unwrap();
        assert_eq!(
            result.value.payload()["vendor_extension"],
            request["vendor_extension"]
        );
        let mut patched = result.value.payload().clone();
        patched["new_extension"] = json!({"private":"opaque"});
        result.value.validate_after_patch(&patched).unwrap();

        let cross_target = ChannelApiIdentity {
            api_id: cross_api,
            ..target
        };
        let failure = assess(request, source, cross_target, false).unwrap_err();
        assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnknownSemanticUnit
        );
        assert!(!format!("{failure:?}").contains("opaque"));
    }
}

#[test]
fn deepseek_chat_preserves_store_false_and_validates_known_controls() {
    let source = DownstreamProtocol::Openai;
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let mut request = text_request(source);
    request["store"] = json!(false);
    let result = assess(request.clone(), source, target, false).unwrap();
    assert_eq!(result.value.payload()["store"], false);
    for (field, path, value) in [
        ("store", "/store", json!(true)),
        ("store", "/store", json!("false")),
        ("logprobs", "/logprobs", json!("true")),
        ("seed", "/seed", json!(42)),
    ] {
        let mut invalid = request.clone();
        invalid[field] = value.clone();
        let failure = assess(invalid, source, target, false).unwrap_err();
        assert_eq!(failure.request_validation.unwrap().path, path);

        let mut patched = result.value.payload().clone();
        patched[field] = value;
        assert_eq!(
            result
                .value
                .validate_after_patch(&patched)
                .unwrap_err()
                .path,
            path
        );
    }
}

#[test]
fn deepseek_chat_maps_completion_limit_alias_and_rejects_conflicting_limits() {
    let mut alias = text_request(DownstreamProtocol::Openai);
    alias.as_object_mut().unwrap().remove("max_tokens");
    alias["max_completion_tokens"] = json!(128);
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    let result = assess(alias.clone(), DownstreamProtocol::Openai, target, false).unwrap();
    assert_eq!(result.value.payload()["max_tokens"], 128);
    assert!(
        result
            .value
            .payload()
            .get("max_completion_tokens")
            .is_none()
    );
    alias["max_tokens"] = json!(256);
    assert_eq!(
        assess(alias, DownstreamProtocol::Openai, target, false)
            .unwrap_err()
            .origin,
        TransformFailureOrigin::DownstreamInput
    );
}

#[test]
fn deepseek_native_original_image_detail_preserves_tool_images_and_is_channel_scoped() {
    for (source, api_id, image_path, request) in [
        (
            DownstreamProtocol::Openai,
            ChannelApiId::ChatCompletions,
            "/messages/1/content/0/image_url/detail",
            json!({"model":"public-model","thinking":{"type":"disabled"},"messages":[
                {"role":"assistant","content":null,"tool_calls":[{"id":"call-image","type":"function","function":{"name":"screenshot","arguments":"{}"}}]},
                {"role":"tool","tool_call_id":"call-image","content":[{"type":"image_url","image_url":{"url":"https://example.com/image.png","detail":"original"}}]}
            ]}),
        ),
        (
            DownstreamProtocol::Responses,
            ChannelApiId::Responses,
            "/input/1/output/0/detail",
            json!({"model":"public-model","input":[
                {"type":"function_call","id":"fn-image","call_id":"call-image","name":"screenshot","arguments":"{}"},
                {"type":"function_call_output","id":"result-image","call_id":"call-image","output":[{"type":"input_image","image_url":"https://example.com/image.png","detail":"original"}]},
                {"role":"user","content":[{"type":"input_image","image_url":"https://example.com/user.png","detail":"original"}]}
            ]}),
        ),
    ] {
        let target = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        for stream in [false, true] {
            let result = assess(request.clone(), source, target, stream).unwrap();
            assert_eq!(
                result.value.payload().pointer(image_path),
                Some(&json!("original"))
            );
            let history = if source == DownstreamProtocol::Openai {
                "messages"
            } else {
                "input"
            };
            assert_eq!(result.value.payload()[history], request[history]);
            let mut patched = result.value.payload().clone();
            *patched.pointer_mut(image_path).unwrap() = json!("future_detail");
            assert!(result.value.validate_after_patch(&patched).is_err());
        }
        let ordinary = ChannelApiIdentity {
            channel_type: if source == DownstreamProtocol::Openai {
                ChannelType::OpenaiCompatible
            } else {
                ChannelType::Openai
            },
            api_id,
        };
        assert!(assess(request, source, ordinary, false).is_err());
    }
    for role in ["system", "assistant"] {
        let request = json!({"model":"public-model","messages":[{"role":role,"content":[{"type":"image_url","image_url":{"url":"https://example.com/image.png","detail":"original"}}]}]});
        assert!(
            assess(
                request,
                DownstreamProtocol::Openai,
                ChannelApiIdentity {
                    channel_type: ChannelType::Deepseek,
                    api_id: ChannelApiId::ChatCompletions
                },
                false
            )
            .is_err()
        );
    }
}

#[test]
fn deepseek_native_responses_accepts_instructions_only_without_inventing_input() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let request = json!({"model":"public-model","instructions":"Explain what this service does."});
    for stream in [false, true] {
        let result = assess(
            request.clone(),
            DownstreamProtocol::Responses,
            target,
            stream,
        )
        .unwrap();
        assert!(result.value.payload().get("input").is_none());
        assert_eq!(
            result.value.payload()["instructions"],
            request["instructions"]
        );
        for value in [
            json!(null),
            json!(true),
            json!({"business":"not instructions"}),
        ] {
            let mut patched = result.value.payload().clone();
            patched["instructions"] = value;
            assert!(result.value.validate_after_patch(&patched).is_err());
        }
        let mut patched = result.value.payload().clone();
        patched["input"] = Value::Null;
        assert!(result.value.validate_after_patch(&patched).is_err());
    }
    assert!(
        assess(
            request,
            DownstreamProtocol::Responses,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses
            },
            false
        )
        .is_err()
    );
    assert!(
        assess(
            json!({"model":"public-model"}),
            DownstreamProtocol::Responses,
            target,
            false
        )
        .is_err()
    );
}

#[test]
fn deepseek_chat_encodes_anthropic_tool_images_as_content_parts_and_preserves_call_identity() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::ChatCompletions,
    };
    for source_image in [
        json!({"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}),
        json!({"type":"url","url":"https://example.com/tool.png"}),
    ] {
        let request = json!({"model":"public-model","max_tokens":64,
        "tools":[{"name":"lookup","input_schema":{"type":"object","properties":{"type":{"const":"business-image"}}}}],
        "messages":[
            {"role":"assistant","content":[{"type":"thinking","thinking":"Inspect the returned image"},{"type":"tool_use","id":"call-image","name":"lookup","input":{"type":"document","source":"business only"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"call-image","content":[{"type":"text","text":"Screenshot:"},{"type":"image","source":source_image}]}]}
        ]});
        for stream in [false, true] {
            let result = assess(
                request.clone(),
                DownstreamProtocol::Anthropic,
                target,
                stream,
            )
            .unwrap();
            let messages = result.value.payload()["messages"].as_array().unwrap();
            let call = messages
                .iter()
                .find_map(|message| {
                    message["tool_calls"]
                        .as_array()
                        .and_then(|calls| calls.first())
                })
                .unwrap();
            assert_eq!(call["id"], "call-image");
            let arguments: Value =
                serde_json::from_str(call["function"]["arguments"].as_str().unwrap()).unwrap();
            assert_eq!(
                arguments,
                json!({"type":"document","source":"business only"})
            );
            let tool = messages
                .iter()
                .find(|message| message["role"] == "tool")
                .unwrap();
            assert_eq!(tool["tool_call_id"], "call-image");
            assert_eq!(
                tool["content"][0],
                json!({"type":"text","text":"Screenshot:"})
            );
            assert_eq!(tool["content"][1]["type"], "image_url");
            let expected = source_image
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("data:image/png;base64,ZmFrZQ==");
            assert_eq!(tool["content"][1]["image_url"]["url"], expected);
            result
                .value
                .validate_after_patch(result.value.payload())
                .unwrap();
            let mut patched = result.value.payload().clone();
            let index = messages
                .iter()
                .position(|message| message["role"] == "tool")
                .unwrap();
            patched["messages"][index]["content"][1]["image_url"]["url"] =
                json!("file:///private.png");
            assert!(result.value.validate_after_patch(&patched).is_err());
        }
        assert!(
            assess(
                request,
                DownstreamProtocol::Anthropic,
                ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::ChatCompletions
                },
                false
            )
            .is_err()
        );
    }
}

#[test]
fn deepseek_native_tool_images_cross_all_three_apis_without_becoming_business_json() {
    for detail in [None, Some("low"), Some("original")] {
        for source in [DownstreamProtocol::Openai, DownstreamProtocol::Responses] {
            let mut image = if source == DownstreamProtocol::Openai {
                json!({"type":"image_url","image_url":{"url":"https://example.com/tool.png"}})
            } else {
                json!({"type":"input_image","image_url":"https://example.com/tool.png"})
            };
            if let Some(detail) = detail {
                if source == DownstreamProtocol::Openai {
                    image["image_url"]["detail"] = json!(detail);
                } else {
                    image["detail"] = json!(detail);
                }
            }
            let request = if source == DownstreamProtocol::Openai {
                json!({"model":"public-model","thinking":{"type":"disabled"},"messages":[
                    {"role":"assistant","tool_calls":[{"id":"call-image","type":"function","function":{"name":"screenshot","arguments":"{\"type\":\"document\"}"}}]},
                    {"role":"tool","tool_call_id":"call-image","content":[{"type":"text","text":"result"},image]}
                ]})
            } else {
                json!({"model":"public-model","reasoning":{"effort":"none"},"input":[
                    {"type":"function_call","id":"fn-image","call_id":"call-image","name":"screenshot","arguments":"{\"type\":\"document\"}"},
                    {"type":"function_call_output","id":"output-image","call_id":"call-image","output":[{"type":"input_text","text":"result"},image]}
                ]})
            };
            for api_id in [
                ChannelApiId::ChatCompletions,
                ChannelApiId::Responses,
                ChannelApiId::Messages,
            ] {
                for stream in [false, true] {
                    let result = assess(
                        request.clone(),
                        source,
                        ChannelApiIdentity {
                            channel_type: ChannelType::Deepseek,
                            api_id,
                        },
                        stream,
                    )
                    .unwrap_or_else(|failure| {
                        panic!("{source:?}/{api_id:?}/{detail:?}/{stream}: {failure:?}")
                    });
                    let body = result.value.payload();
                    match api_id {
                        ChannelApiId::ChatCompletions => {
                            let output = body["messages"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|message| message["role"] == "tool")
                                .unwrap();
                            assert_eq!(output["tool_call_id"], "call-image");
                            assert_eq!(output["content"][1]["type"], "image_url");
                            assert_eq!(
                                output["content"][1]["image_url"]["url"],
                                "https://example.com/tool.png"
                            );
                            assert_eq!(
                                output["content"][1]["image_url"]
                                    .get("detail")
                                    .and_then(Value::as_str),
                                detail
                            );
                        }
                        ChannelApiId::Responses => {
                            let output = body["input"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|item| item["type"] == "function_call_output")
                                .unwrap();
                            assert_eq!(output["call_id"], "call-image");
                            assert_eq!(output["output"][1]["type"], "input_image");
                            assert_eq!(
                                output["output"][1]["image_url"],
                                "https://example.com/tool.png"
                            );
                            assert_eq!(
                                output["output"][1].get("detail").and_then(Value::as_str),
                                detail
                            );
                        }
                        ChannelApiId::Messages => {
                            let output = body["messages"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .flat_map(|message| message["content"].as_array().unwrap())
                                .find(|part| part["type"] == "tool_result")
                                .unwrap();
                            assert_eq!(output["tool_use_id"], "call-image");
                            assert_eq!(
                                output["content"][1],
                                json!({"type":"image","source":{"type":"url","url":"https://example.com/tool.png"}})
                            );
                            if detail.is_some() {
                                assert!(result.summary.facts.iter().any(|fact| fact.semantic_unit
                                    == TransformSemanticUnit::ImageUrl
                                    && fact.action == TransformAction::Drop
                                    && fact.outcome == TransformOutcomeKind::ControlledLossMinor));
                            }
                        }
                        _ => unreachable!(),
                    }
                    result.value.validate_after_patch(body).unwrap();
                }
            }
        }
    }
}

#[test]
fn deepseek_inline_image_file_data_stays_an_image_and_never_enables_files_api() {
    for role in ["user", "tool"] {
        for filename in [None, Some("misleading.pdf")] {
            let mut file = json!({"file_data":"data:image/png;base64,ZmFrZQ=="});
            if let Some(filename) = filename {
                file["filename"] = json!(filename);
            }
            let image = json!({"type":"file","file":file});
            let messages = if role == "user" {
                json!([{"role":"user","content":[image]}])
            } else {
                json!([
                    {"role":"assistant","tool_calls":[{"id":"call-inline","type":"function","function":{"name":"image","arguments":"{}"}}]},
                    {"role":"tool","tool_call_id":"call-inline","content":[image]}
                ])
            };
            let request =
                json!({"model":"public-model","thinking":{"type":"disabled"},"messages":messages});
            for api_id in [
                ChannelApiId::ChatCompletions,
                ChannelApiId::Responses,
                ChannelApiId::Messages,
            ] {
                for stream in [false, true] {
                    let result = assess(
                        request.clone(),
                        DownstreamProtocol::Openai,
                        ChannelApiIdentity {
                            channel_type: ChannelType::Deepseek,
                            api_id,
                        },
                        stream,
                    )
                    .unwrap_or_else(|failure| {
                        panic!("{role}/{filename:?}/{api_id:?}/{stream}: {failure:?}")
                    });
                    let body = result.value.payload();
                    if api_id == ChannelApiId::ChatCompletions {
                        assert_eq!(body["messages"], request["messages"]);
                    } else if api_id == ChannelApiId::Responses {
                        let item = body["input"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|item| {
                                if role == "tool" {
                                    item["type"] == "function_call_output"
                                } else {
                                    item["type"] == "message" && item["role"] == "user"
                                }
                            })
                            .unwrap();
                        let image = if role == "tool" {
                            &item["output"][0]
                        } else {
                            &item["content"][0]
                        };
                        assert_eq!(image["type"], "input_image");
                        assert_eq!(image["image_url"], "data:image/png;base64,ZmFrZQ==");
                    } else {
                        let image = body["messages"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .flat_map(|message| message["content"].as_array().unwrap())
                            .find_map(|part| {
                                if part["type"] == "image" {
                                    Some(part)
                                } else if part["type"] == "tool_result" {
                                    Some(&part["content"][0])
                                } else {
                                    None
                                }
                            })
                            .unwrap();
                        assert_eq!(
                            image,
                            &json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}})
                        );
                    }
                    result.value.validate_after_patch(body).unwrap();
                }
            }
            let target = ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::ChatCompletions,
            };
            let index = if role == "tool" { 1 } else { 0 };
            for file in [
                json!({"file_data":"data:application/pdf;base64,ZmFrZQ=="}),
                json!({"file_data":"data:image/png;base64,INVALID"}),
                json!({"file_data":"https://example.com/image.png"}),
                json!({"file_id":"file-api-existing-image"}),
                json!({"file_data":"data:image/png;base64,ZmFrZQ==","file_id":"file-api-existing-image"}),
                json!({"file_data":"data:image/png;base64,ZmFrZQ==","filename":true}),
            ] {
                let mut patched = request.clone();
                patched["messages"][index]["content"][0]["file"] = file;
                assert!(assess(patched, DownstreamProtocol::Openai, target, false).is_err());
            }
        }
    }
}

#[test]
fn deepseek_instructions_only_crosses_to_chat_without_inventing_user_history() {
    let request = json!({"model":"public-model","instructions":"Explain what this service does."});
    for stream in [false, true] {
        let result = assess(
            request.clone(),
            DownstreamProtocol::Responses,
            ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::ChatCompletions,
            },
            stream,
        )
        .unwrap();
        assert_eq!(
            result.value.payload()["messages"],
            json!([{"role":"system","content":"Explain what this service does."}])
        );
        assert!(
            assess(
                request.clone(),
                DownstreamProtocol::Responses,
                ChannelApiIdentity {
                    channel_type: ChannelType::Deepseek,
                    api_id: ChannelApiId::Messages
                },
                stream
            )
            .is_err()
        );
    }
}

#[test]
fn deepseek_native_media_and_tool_history_reject_unproven_parts_without_cleaning_business_data() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Deepseek,
        api_id: ChannelApiId::Responses,
    };
    let request = json!({"model":"public-model","input":[
        {"type":"function_call","id":"fn-1","call_id":"call-img","name":"image","arguments":"{}"},
        {"type":"function_call_output","id":"out-1","call_id":"call-img","output":[{"type":"input_image","image_url":"https://example.com/image.png"}]}
    ]});
    for value in [
        json!({"type":"image","image_url":"https://example.com/image.png"}),
        json!({"type":"future_image","data":{"type":"business"}}),
        json!({"type":"input_image","image_url":format!("https://example.com/{}", "x".repeat(8193))}),
        json!({"type":"input_image","file_id":"file-api-existing"}),
    ] {
        let mut patched = request.clone();
        patched["input"][1]["output"][0] = value;
        let before = patched.clone();
        assert!(
            assess(
                patched.clone(),
                DownstreamProtocol::Responses,
                target,
                false
            )
            .is_err()
        );
        assert_eq!(patched, before);
    }
    let source = json!({"model":"public-model","thinking":{"type":"disabled"},"messages":[
        {"role":"assistant","tool_calls":[{"id":"call-img","type":"function","function":{"name":"image","arguments":"{}"}}]},
        {"role":"tool","tool_call_id":"call-img","content":[{"type":"image_url","image_url":{"url":"https://example.com/image.png"}}]}
    ]});
    for (key, value) in [
        ("refusal", json!("refused")),
        ("reasoning_content", json!("tool is not the assistant")),
        (
            "tool_calls",
            json!([{"id":"illegal","type":"function","function":{"name":"image","arguments":"{}"}}]),
        ),
    ] {
        let mut patched = source.clone();
        patched["messages"][1][key] = value;
        assert!(assess(patched, DownstreamProtocol::Openai, target, false).is_err());
    }
}

#[test]
fn clinepass_requires_complete_manual_model_identity_and_materializes_both_stream_modes() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    for source in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        for stream in [false, true] {
            let request = text_request(source);
            let proof = assess_generation_request(
                &crate::test_transform_context(),
                request,
                source,
                target,
                "cline-pass/unknown-provider/future-model",
                stream,
                ChannelRequestPolicy::default(),
            )
            .unwrap()
            .value;
            assert_eq!(
                proof.payload()["model"],
                "cline-pass/unknown-provider/future-model"
            );
            assert_eq!(proof.payload()["stream"], stream);
            proof.validate_after_patch(proof.payload()).unwrap();
            let mut patch = proof.payload().clone();
            patch["stream"] = json!(!stream);
            assert!(proof.validate_after_patch(&patch).is_err());
        }
    }
    let proof = assess(
        text_request(DownstreamProtocol::Openai),
        DownstreamProtocol::Openai,
        target,
        false,
    )
    .unwrap()
    .value;
    for (field, value) in [
        ("model", json!("deepseek/deepseek-flash")),
        ("stream", Value::Null),
    ] {
        let mut patched = proof.payload().clone();
        patched[field] = value;
        assert!(
            validate_final_generation_request_for_downstream(
                &patched,
                Some(DownstreamProtocol::Openai),
                UpstreamProtocol::Openai,
                &target
            )
            .is_err()
        );
    }
    for bad in [
        "",
        "deepseek/deepseek-flash",
        "cline-pass/",
        "CLINE-PASS/future-model",
        "cline-pass/has space",
        "cline-pass//model",
    ] {
        assert!(
            assess_generation_request(
                &crate::test_transform_context(),
                text_request(DownstreamProtocol::Openai),
                DownstreamProtocol::Openai,
                target,
                bad,
                false,
                ChannelRequestPolicy::default(),
            )
            .is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn clinepass_preserves_native_tool_reasoning_and_business_data_and_rejects_bad_history() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    let request = json!({"model":"public","messages":[
        {"role":"user","content":"hello"},
        {"role":"assistant","content":null,"reasoning":"plan","reasoning_content":"plan","reasoning_details":[{"type":"reasoning.encrypted","data":"opaque"}],"tool_calls":[
            {"id":"a","type":"function","function":{"name":"lookup","arguments":"{\"signature\":\"business\"}"}},
            {"id":"b","type":"function","function":{"name":"lookup","arguments":"{}"}}]},
        {"role":"tool","tool_call_id":"b","content":"{\"data\":{},\"success\":true}"},
        {"role":"tool","tool_call_id":"a","content":"ok"}],
        "tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object","properties":{"conversation":{"type":"string"},"signature":{"type":"string"}}}}}],
        "native_extension":{"stream":"business"},"temperature":1.2});
    let proof = assess(request.clone(), DownstreamProtocol::Openai, target, false)
        .unwrap()
        .value;
    for field in ["messages", "tools", "native_extension"] {
        assert_eq!(proof.payload()[field], request[field]);
    }
    for (pointer, value) in [
        ("/messages/2/tool_call_id", json!("unknown")),
        ("/messages/1/tool_calls/1/id", json!("a")),
        (
            "/messages/1/tool_calls/0/function/arguments",
            json!("not-json"),
        ),
        ("/messages/1/reasoning_content", json!("different")),
        ("/messages/1/reasoning_details", json!("wrong")),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        assert!(
            assess(bad, DownstreamProtocol::Openai, target, false).is_err(),
            "{pointer}"
        );
    }
    let mut missing = request.clone();
    missing["messages"].as_array_mut().unwrap().pop();
    assert!(assess(missing, DownstreamProtocol::Openai, target, false).is_err());
    for (field, value) in [
        ("n", json!(2)),
        ("store", json!(true)),
        ("reasoning_effort", json!("future")),
        ("previous_response_id", json!("remote")),
    ] {
        let mut patch = proof.payload().clone();
        patch[field] = value;
        assert!(proof.validate_after_patch(&patch).is_err(), "{field}");
    }
}

#[test]
fn clinepass_refuses_vendor_opaque_state_and_unspecified_reasoning_effort() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    for (source, request) in [
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"public","max_tokens":128,"thinking":{"type":"adaptive"},"messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"public","max_tokens":128,"messages":[{"role":"assistant","content":[{"type":"thinking","thinking":"plan","signature":"OPAQUE_PRIVATE_MARKER"}]},{"role":"user","content":"continue"}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"public","input":[{"type":"reasoning","encrypted_content":"OPAQUE_PRIVATE_MARKER"},{"role":"user","content":"continue"}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"public","max_tokens":4096,"thinking":{"type":"enabled","budget_tokens":1024},"output_config":{"effort":"high"},"messages":[{"role":"user","content":"hello"}]}),
        ),
    ] {
        let err = assess(request, source, target, false).unwrap_err();
        assert_eq!(err.reason_code, TransformReasonCode::UnsupportedReasoning);
        assert!(!format!("{err:?}").contains("OPAQUE_PRIVATE_MARKER"));
    }
}

#[test]
fn clinepass_materializes_base64_image_from_each_wire_without_altering_schema() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    for (source, request) in [
        (
            DownstreamProtocol::Openai,
            json!({"model":"public","messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}]}]}),
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"public","input":[{"role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,ZmFrZQ=="}]}]}),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"public","max_tokens":128,"messages":[{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}}]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[{"inlineData":{"mimeType":"image/png","data":"ZmFrZQ=="}}]}]}),
        ),
    ] {
        for stream in [false, true] {
            let proof = assess(request.clone(), source, target, stream)
                .unwrap()
                .value;
            assert_eq!(
                proof.payload()["messages"][0]["content"][0]["image_url"]["url"],
                "data:image/png;base64,ZmFrZQ=="
            );
            proof.validate_after_patch(proof.payload()).unwrap();
        }
    }
}

#[test]
fn clinepass_preserves_cross_wire_function_references_and_refuses_missing_source_ids() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Clinepass,
        api_id: ChannelApiId::ChatCompletions,
    };
    for (source, request, id_pointer) in [
        (
            DownstreamProtocol::Openai,
            json!({"model":"public","messages":[{"role":"assistant","tool_calls":[{"id":"call-business","type":"function","function":{"name":"lookup","arguments":"{\"conversation\":\"business\"}"}}]},{"role":"tool","tool_call_id":"call-business","content":"{\"success\":true}"}]}),
            "/messages/0/tool_calls/0/id",
        ),
        (
            DownstreamProtocol::Responses,
            json!({"model":"public","input":[{"type":"function_call","id":"item-business","call_id":"call-business","name":"lookup","arguments":"{\"conversation\":\"business\"}"},{"type":"function_call_output","call_id":"call-business","output":"{\"success\":true}"}]}),
            "/input/0/call_id",
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"model":"public","max_tokens":128,"messages":[{"role":"assistant","content":[{"type":"tool_use","id":"call-business","name":"lookup","input":{"conversation":"business"}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"call-business","content":"{\"success\":true}"}]}]}),
            "/messages/0/content/0/id",
        ),
    ] {
        for stream in [false, true] {
            let proof = assess(request.clone(), source, target, stream)
                .unwrap()
                .value;
            assert_eq!(
                proof.payload()["messages"][0]["tool_calls"][0]["id"],
                "call-business"
            );
            assert_eq!(
                serde_json::from_str::<Value>(
                    proof.payload()["messages"][0]["tool_calls"][0]["function"]["arguments"]
                        .as_str()
                        .unwrap()
                )
                .unwrap(),
                json!({"conversation":"business"})
            );
            assert_eq!(
                proof.payload()["messages"][1]["tool_call_id"],
                "call-business"
            );
            assert_eq!(
                proof.payload()["messages"][1]["content"],
                "{\"success\":true}"
            );
        }
        let mut bad = request.clone();
        *bad.pointer_mut(id_pointer).unwrap() = Value::Null;
        assert!(assess(bad, source, target, false).is_err());
        let (parent, key) = id_pointer.rsplit_once('/').unwrap();
        let mut missing = request.clone();
        missing
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        assert!(assess(missing, source, target, false).is_err());
    }
    let history = assess(json!({"model":"public","input":[
        {"type":"message","role":"assistant","content":[{"type":"output_text","text":"earlier answer","annotations":[]}]},
        {"type":"message","role":"user","content":[{"type":"input_text","text":"continue"}]}
    ]}), DownstreamProtocol::Responses, target, false).unwrap().value;
    assert_eq!(
        history.payload()["messages"][0]["content"],
        "earlier answer"
    );
    for source in [
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        let mut request = text_request(source);
        request["future_control"] = json!({"conversation":"critical"});
        assert!(assess(request, source, target, false).is_err());
    }
}

#[test]
fn ordinary_responses_rejects_max_without_relabeling_it_as_xhigh() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::ResponsesCompatible,
        api_id: ChannelApiId::Responses,
    };
    for (effort, legal) in [("max", false), ("xhigh", true)] {
        let mut request = text_request(DownstreamProtocol::Anthropic);
        request["thinking"] = json!({"type":"adaptive"});
        request["output_config"] = json!({"effort":effort});
        let result = assess(request, DownstreamProtocol::Anthropic, target, false);
        if legal {
            assert_eq!(
                result.unwrap().value.payload().pointer("/reasoning/effort"),
                Some(&json!(effort))
            );
        } else {
            let failure = result.unwrap_err();
            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
            assert_eq!(
                failure.semantic_unit,
                TransformSemanticUnit::ReasoningContent
            );
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnsupportedReasoning
            );
        }
    }
}

#[test]
fn official_openai_chat_rejects_max_before_dispatch_and_after_patch() {
    let target = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        let mut request = text_request(DownstreamProtocol::Anthropic);
        request["thinking"] = json!({"type":"adaptive"});
        request["output_config"] = json!({"effort":effort});
        // Anthropic does not accept none/minimal as explicit output effort.
        if matches!(effort, "none" | "minimal") {
            request = text_request(DownstreamProtocol::Openai);
            request["reasoning_effort"] = json!(effort);
        }
        let source = if matches!(effort, "none" | "minimal") {
            DownstreamProtocol::Openai
        } else {
            DownstreamProtocol::Anthropic
        };
        let result = assess(request, source, target, false);
        if effort == "max" {
            let failure = result.unwrap_err();
            assert_eq!(failure.origin, TransformFailureOrigin::TargetCapability);
            assert_eq!(
                failure.semantic_unit,
                TransformSemanticUnit::ReasoningContent
            );
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::UnsupportedReasoning
            );
        } else {
            let proof = result.unwrap().value;
            assert_eq!(proof.payload()["reasoning_effort"], effort);
            let mut patched = proof.payload().clone();
            patched["reasoning_effort"] = json!("max");
            assert_eq!(
                proof.validate_after_patch(&patched).unwrap_err().path,
                "/reasoning_effort"
            );
        }
    }
    let mut native = text_request(DownstreamProtocol::Openai);
    native["reasoning_effort"] = json!("max");
    assert!(assess(native, DownstreamProtocol::Openai, target, false).is_err());
}

#[test]
fn deepseek_rejects_tool_result_ids_on_non_tool_roles_without_panicking() {
    for api_id in [
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
    ] {
        let target = ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id,
        };
        for role in ["assistant", "user", "system"] {
            for carrier in [
                json!({"reasoning_content":"thought"}),
                json!({"refusal":"refused"}),
                json!({"tool_calls":[{"id":"nested","type":"function","function":{"name":"lookup","arguments":"{}"}}]}),
                json!({}),
            ] {
                let mut message = json!({"role":role,"tool_call_id":"call-1","content":"result"});
                message
                    .as_object_mut()
                    .unwrap()
                    .extend(carrier.as_object().unwrap().clone());
                let request = json!({"model":"public-model","messages":[message]});
                let failure =
                    assess(request.clone(), DownstreamProtocol::Openai, target, false).unwrap_err();
                assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
                assert_eq!(failure.semantic_unit, TransformSemanticUnit::ToolResult);
                assert_eq!(
                    failure.reason_code,
                    TransformReasonCode::InvalidProtocolShape
                );
                // The direct cross-wire transform also validates before its
                // infallible DeepSeek tool-content conversion.
                if api_id != ChannelApiId::ChatCompletions {
                    assert!(
                        super::super::transform::transform_deepseek_request_data(
                            &crate::test_transform_context(),
                            request,
                            DownstreamProtocol::Openai,
                            target
                                .definition()
                                .unwrap()
                                .request_contract
                                .wire_protocol(),
                            false,
                        )
                        .is_err()
                    );
                }
            }
        }
    }
}
