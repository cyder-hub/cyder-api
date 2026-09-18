use super::*;
use cyder_domain::channel::{CHANNEL_RULES_VERSION, ChannelApiId, ChannelType};
use serde_json::json;

mod advanced;
mod shapes;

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
    assess_generation_request(
        &crate::test_transform_context(),
        payload,
        source,
        target,
        "upstream-model",
        stream,
    )
}

#[test]
fn all_ten_generation_apis_assess_each_downstream_without_guessing_channel_identity() {
    let mut apis = 0;
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            if api.operation != RequestOperation::Generation {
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
                    if source != DownstreamProtocol::Gemini {
                        payload["stream"] = json!(is_stream);
                    }
                    let result = assess(payload, source, target, is_stream)
                        .unwrap_or_else(|failure| panic!("{source:?}->{target:?}: {failure:?}"));
                    let proof = &result.value;
                    assert_eq!(proof.target_api(), target);
                    assert_eq!(proof.target_contract(), api.request_contract);
                    assert_eq!(proof.rules_version(), CHANNEL_RULES_VERSION);
                    assert!(proof.retained_parameter_actions().len() <= 6);
                    assert_eq!(proof.omitted_diagnostic_count(), 0);
                    assert!(!format!("{proof:?}").contains("PRIVATE_BODY_MARKER"));
                    assert!(!format!("{proof:?}").contains("upstream-model"));
                    if api.request_contract.wire_protocol() != UpstreamProtocol::Gemini {
                        assert_eq!(proof.payload()["model"], "upstream-model");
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
    assert_eq!(apis, 10);
}

#[test]
fn all_generation_apis_preserve_portable_tools_and_refuse_unmapped_critical_constraints() {
    let mut cells = 0;
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            if api.operation != RequestOperation::Generation {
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
                    if wire == UpstreamProtocol::Gemini {
                        let failure =
                            result.expect_err("critical strict tool semantics must not disappear");
                        assert_eq!(
                            failure.reason_code,
                            TransformReasonCode::ToolStrictnessNotPortable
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
                    if wire == UpstreamProtocol::Gemini {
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
    assert_eq!(cells, 180);
}

#[test]
fn all_generation_apis_check_strict_schema_constraints_and_business_property_boundaries() {
    let safe_schema = json!({"type":"object","properties":{
        "propertyOrdering":{"type":"string"},"pattern":{"type":"string"},
        "google":{"type":"number","minimum":0,"maximum":10}
    },"required":["propertyOrdering"],"additionalProperties":false,
        "vendor_schema_keyword":{"pattern":"business","propertyOrdering":"business"}});
    let mut cells = 0;
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            if api.operation != RequestOperation::Generation {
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
                        if unsupported && gemini_subset_target {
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
    assert_eq!(cells, 160);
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
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            if api.operation != RequestOperation::Generation {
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
                        if *unsupported && subset_target {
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
    assert_eq!(cells, 320);
}

#[test]
fn all_generation_apis_preserve_real_tool_media_or_refuse_text_only_history() {
    let mut cells = 0;
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            if api.operation != RequestOperation::Generation {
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
                        if wire == UpstreamProtocol::Gemini
                            || wire == UpstreamProtocol::Openai && media != "text"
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
    assert_eq!(cells, 120);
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
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            if api.operation != RequestOperation::Generation {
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
                        if *unsupported && subset_target {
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
    assert_eq!(cells, 880);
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
                false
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
                && fact.reason_code == TransformReasonCode::SyntheticEnvelope)
    );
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
