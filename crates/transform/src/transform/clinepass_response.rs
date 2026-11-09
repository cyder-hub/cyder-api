//! ClinePass owns the non-stream success/data envelope. SSE never uses it.
use super::*;
use crate::transform_failure;
use serde_json::Value;

fn invalid(reason: TransformReasonCode) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::UpstreamPayload,
        TransformPhase::ResponseDecode,
        TransformSemanticUnit::ResponseEnvelope,
        reason,
        None,
    )
}

pub(super) fn unwrap_bytes(raw: &[u8]) -> Result<&[u8], TransformFailure> {
    let content = usage_body_bytes(raw)?;
    let envelope: Value = serde_json::from_slice(raw)
        .map_err(|_| invalid(TransformReasonCode::InvalidProtocolShape))?;
    if envelope.get("success") != Some(&Value::Bool(true)) {
        return Err(invalid(TransformReasonCode::UpstreamApplicationFailed));
    }
    Ok(content)
}

/// Meter capture remains independent of completion content and platform outcome.
/// A well-formed failure envelope can still report actual dispatched usage.
pub(super) fn usage_body_bytes(raw: &[u8]) -> Result<&[u8], TransformFailure> {
    let pairs: super::channel_usage::ObjectPairs<'_> = serde_json::from_slice(raw)
        .map_err(|_| invalid(TransformReasonCode::InvalidProtocolShape))?;
    let mut success = None;
    let mut data = None;
    for (key, value) in pairs.0 {
        match key.as_str() {
            "success" if success.replace(value).is_some() => {
                return Err(invalid(TransformReasonCode::InvalidProtocolShape));
            }
            "data" if data.replace(value).is_some() => {
                return Err(invalid(TransformReasonCode::InvalidProtocolShape));
            }
            _ => {}
        }
    }
    if success.is_none_or(|success| !matches!(success.get(), "true" | "false")) {
        return Err(invalid(TransformReasonCode::InvalidProtocolShape));
    }
    let data = data.ok_or_else(|| invalid(TransformReasonCode::InvalidProtocolShape))?;
    let value: Value = serde_json::from_str(data.get())
        .map_err(|_| invalid(TransformReasonCode::InvalidProtocolShape))?;
    if !value.is_object() {
        return Err(invalid(TransformReasonCode::InvalidProtocolShape));
    }
    Ok(data.get().as_bytes())
}

pub(super) fn unwrap_value(mut value: Value) -> Result<Value, TransformFailure> {
    if value.get("success") != Some(&Value::Bool(true)) {
        return Err(invalid(TransformReasonCode::UpstreamApplicationFailed));
    }
    let data = value
        .as_object_mut()
        .and_then(|object| object.remove("data"))
        .ok_or_else(|| invalid(TransformReasonCode::InvalidProtocolShape))?;
    validate_completion(&data)?;
    Ok(data)
}

fn validate_completion(value: &Value) -> Result<(), TransformFailure> {
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(invalid(TransformReasonCode::UpstreamApplicationFailed));
    }
    if !value.is_object()
        || value.get("object").and_then(Value::as_str) != Some("chat.completion")
        || !value
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        || !value
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices.len() == 1
                    && choices.iter().all(|choice| {
                        choice.get("index").and_then(Value::as_u64).is_some()
                            && choice.pointer("/message/role").and_then(Value::as_str)
                                == Some("assistant")
                            && matches!(
                                choice.get("finish_reason").and_then(Value::as_str),
                                Some(
                                    "stop"
                                        | "length"
                                        | "tool_calls"
                                        | "function_call"
                                        | "content_filter"
                                )
                            )
                    })
            })
    {
        return Err(invalid(TransformReasonCode::InvalidProtocolShape));
    }
    for choice in value["choices"].as_array().expect("validated choices") {
        let calls = choice
            .pointer("/message/tool_calls")
            .filter(|calls| !calls.is_null());
        if let Some(calls) = calls {
            let calls = calls
                .as_array()
                .filter(|calls| !calls.is_empty())
                .ok_or_else(|| invalid(TransformReasonCode::InvalidProtocolShape))?;
            let mut ids = std::collections::BTreeSet::new();
            for call in calls {
                let valid = call["type"] == "function"
                    && call
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| !id.trim().is_empty() && ids.insert(id))
                    && call
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .is_some_and(|name| !name.trim().is_empty())
                    && call
                        .pointer("/function/arguments")
                        .and_then(Value::as_str)
                        .and_then(|arguments| serde_json::from_str::<Value>(arguments).ok())
                        .is_some_and(|arguments| arguments.is_object());
                if !valid {
                    return Err(invalid(TransformReasonCode::InvalidProtocolShape));
                }
            }
        } else if choice["finish_reason"] == "tool_calls" {
            return Err(invalid(TransformReasonCode::InvalidProtocolShape));
        }
    }
    Ok(())
}

/// Normalize a content-codec scratch copy; the actual native body stays intact.
pub(super) fn prepare_content(data: &mut Value, cross_wire: bool) -> Result<(), TransformFailure> {
    prepare_blocks(
        data,
        cross_wire,
        "message",
        TransformPhase::ResponseDecode,
        TransformPhase::ResponseEncode,
    )
}

pub(super) fn prepare_stream_content(
    data: &mut Value,
    cross_wire: bool,
) -> Result<(), TransformFailure> {
    prepare_blocks(
        data,
        cross_wire,
        "delta",
        TransformPhase::StreamDecode,
        TransformPhase::StreamEncode,
    )
}

fn prepare_blocks(
    data: &mut Value,
    cross_wire: bool,
    field: &str,
    decode_phase: TransformPhase,
    encode_phase: TransformPhase,
) -> Result<(), TransformFailure> {
    let invalid_shape = || {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            decode_phase,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::InvalidProtocolShape,
            None,
        )
    };
    for choice in data
        .get_mut("choices")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let message = choice
            .get_mut(field)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| invalid_shape())?;
        for field in ["reasoning", "reasoning_content"] {
            if message
                .get(field)
                .is_some_and(|value| !value.is_null() && !value.is_string())
            {
                return Err(invalid_shape());
            }
        }
        let reasoning = message
            .get("reasoning")
            .filter(|value| !value.is_null())
            .cloned();
        if let Some(reasoning) = reasoning {
            if message
                .get("reasoning_content")
                .is_some_and(|value| !value.is_null() && *value != reasoning)
            {
                return Err(invalid_shape());
            }
            message.insert("reasoning_content".into(), reasoning);
        }
        if let Some(details) = message
            .get("reasoning_details")
            .filter(|value| !value.is_null())
        {
            let details = details
                .as_array()
                .filter(|details| details.iter().all(Value::is_object))
                .ok_or_else(|| invalid_shape())?;
            if cross_wire
                && details.iter().any(|detail| {
                    detail["type"] != "reasoning.text"
                        || !detail.get("text").is_some_and(Value::is_string)
                })
            {
                return Err(transform_failure(
                    TransformFailureOrigin::TargetCapability,
                    encode_phase,
                    TransformSemanticUnit::ReasoningContent,
                    TransformReasonCode::UnsupportedReasoning,
                    None,
                ));
            }
            if cross_wire && !details.is_empty() {
                let text = details
                    .iter()
                    .filter_map(|detail| detail["text"].as_str())
                    .collect::<String>();
                if message
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .is_some_and(|reasoning| reasoning != text)
                {
                    return Err(transform_failure(
                        TransformFailureOrigin::TargetCapability,
                        encode_phase,
                        TransformSemanticUnit::ReasoningContent,
                        TransformReasonCode::UnsupportedReasoning,
                        None,
                    ));
                }
                super::diagnostics::record_captured_transform_fact(TransformDiagnosticFact {
                    sequence: 0,
                    phase: decode_phase,
                    semantic_unit: TransformSemanticUnit::Metadata,
                    outcome: TransformOutcomeKind::ControlledLossMinor,
                    action: TransformAction::Drop,
                    reason_code: TransformReasonCode::UnsupportedContent,
                    safe_summary: None,
                });
                if message.get("reasoning_content").is_none_or(Value::is_null) {
                    message.insert("reasoning_content".into(), Value::String(text));
                }
            }
        }
        message.remove("reasoning");
        message.remove("reasoning_details");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_usage::{WireMeter, WireUsageProfile, WireValue};
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
    use serde_json::json;
    fn identity() -> ChannelApiIdentity {
        ChannelApiIdentity {
            channel_type: ChannelType::Clinepass,
            api_id: ChannelApiId::ChatCompletions,
        }
    }
    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "testdata/channel_contracts/clinepass_non_stream_wrapped.json"
        ))
        .unwrap()
    }
    fn transformed(
        value: Value,
        target: DownstreamProtocol,
    ) -> TransformResult<super::super::response::ResponseTransformValue> {
        super::super::response::transform_result_for_channel_api_bytes(
            &crate::test_transform_context(),
            &serde_json::to_vec(&value).unwrap(),
            &identity(),
            target,
            None,
        )
    }

    #[test]
    fn clinepass_failed_delivery_and_platform_failure_do_not_erase_independent_reported_usage() {
        for platform_failure in [false, true] {
            let mut original = fixture();
            if platform_failure {
                original["success"] = serde_json::json!(false);
            } else {
                original["data"]["choices"] = serde_json::json!([]);
            }
            let raw = serde_json::to_vec(&original).unwrap();
            let observed =
                super::super::channel_usage::observe_channel_non_stream_generation_usage_bytes(
                    &raw,
                    &identity(),
                    true,
                )
                .unwrap()
                .unwrap();
            assert!(
                matches!(observed.meters().get(WireMeter::TokenUncachedInput),WireValue::Known { quantity,..} if quantity.get()==38)
            );
            assert!(
                matches!(observed.meters().get(WireMeter::TokenOutput),WireValue::Known { quantity,..} if quantity.get()==42)
            );
            assert!(transformed(original, DownstreamProtocol::Openai).is_err());
        }
    }
    #[test]
    fn clinepass_original_bytes_observer_preserves_duplicate_conflicts_without_reading_platform_costs()
     {
        let original = fixture();
        let raw = serde_json::to_vec(&original).unwrap();
        let usage = super::super::channel_usage::observe_channel_non_stream_generation_usage_bytes(
            &raw,
            &identity(),
            true,
        )
        .unwrap()
        .unwrap();
        assert!(
            matches!(usage.meters().get(WireMeter::TokenUncachedInput),WireValue::Known { quantity,..} if quantity.get()==38)
        );
        let content = serde_json::to_string(&original).unwrap().replace(
            "\"cached_tokens\":0",
            "\"cached_tokens\":60,\"cached_tokens\":0",
        );
        let usage = super::super::channel_usage::observe_channel_non_stream_generation_usage_bytes(
            content.as_bytes(),
            &identity(),
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            usage.meters().get(WireMeter::TokenUncachedInput),
            WireValue::Unavailable
        );
        assert_eq!(
            usage.meters().get(WireMeter::TokenCacheRead),
            WireValue::Unavailable
        );
        assert!(
            matches!(usage.meters().get(WireMeter::TokenOutput),WireValue::Known { quantity,..} if quantity.get()==42)
        );
        let result = super::super::response::transform_result_for_channel_api_bytes(
            &crate::test_transform_context(),
            content.as_bytes(),
            &identity(),
            DownstreamProtocol::Openai,
            None,
        )
        .unwrap()
        .value;
        assert!(result.projection_usage.is_none());
        for value in [
            json!(-1),
            json!(1.5),
            json!("42"),
            json!(18446744073709551615u64),
        ] {
            let mut bad = original.clone();
            bad["data"]["usage"]["completion_tokens"] = value;
            let raw = serde_json::to_vec(&bad).unwrap();
            let usage =
                super::super::channel_usage::observe_channel_non_stream_generation_usage_bytes(
                    &raw,
                    &identity(),
                    true,
                )
                .unwrap()
                .unwrap();
            assert_eq!(
                usage.meters().get(WireMeter::TokenOutput),
                WireValue::Unavailable
            );
        }
        let mut foreign = original.clone();
        foreign["data"]["usage"]["prompt_cache_hit_tokens"] = json!(38);
        foreign["data"]["usage"]["prompt_cache_miss_tokens"] = json!(0);
        foreign["data"]["usage"]["cost"] = json!(999999);
        let raw = serde_json::to_vec(&foreign).unwrap();
        let same = super::super::channel_usage::observe_channel_non_stream_generation_usage_bytes(
            &raw,
            &identity(),
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            same,
            super::super::channel_usage::observe_channel_non_stream_generation_usage_bytes(
                &serde_json::to_vec(&original).unwrap(),
                &identity(),
                true
            )
            .unwrap()
            .unwrap()
        );
    }
    #[test]
    fn clinepass_wrapped_non_stream_sample_delivers_inner_completion_and_exact_usage_to_four_targets()
     {
        let original = fixture();
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let result = transformed(original.clone(), target).unwrap().value;
            assert_eq!(
                result.application_outcome,
                super::super::response::ResponseApplicationOutcome::Success
            );
            let projected = result.projection_usage.unwrap();
            assert_eq!(
                (
                    projected.input_tokens,
                    projected.output_tokens,
                    projected.total_tokens
                ),
                (38, 42, 80)
            );
            assert_eq!(projected.reasoning_tokens, Some(32));
            assert!(result.value.get("success").is_none());
            let body = serde_json::to_string(&result.value).unwrap();
            assert!(body.contains("Hello! How can I help you today?"));
            assert!(body.contains("A synthetic greeting needs a brief answer."));
            if target == DownstreamProtocol::Openai {
                assert_eq!(result.value, original["data"]);
            }
        }
        let raw = serde_json::to_vec(&original).unwrap();
        let inner = unwrap_bytes(&raw).unwrap();
        let usage = super::super::channel_usage::observe_channel_generation_usage_bytes(
            inner,
            &identity(),
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(usage.profile(), WireUsageProfile::ClinepassChatConversation);
        assert_eq!(
            usage.meters().get(WireMeter::TokenCacheWrite),
            WireValue::NotApplicable
        );
        assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap(), original);
    }

    #[test]
    fn clinepass_non_stream_allows_unknown_extensions_but_rejects_malformed_known_fields() {
        let mut extended = fixture();
        extended["future_envelope_extension"] = json!({"opaque": true});
        extended["data"]["future_root_extension"] = json!(["opaque"]);
        extended["data"]["choices"][0]["future_choice_extension"] = json!(1);
        extended["data"]["choices"][0]["message"]["future_message_extension"] =
            json!({"opaque": true});
        extended["data"]["usage"]["future_usage_extension"] = json!("opaque");

        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let result = transformed(extended.clone(), target)
                .unwrap_or_else(|error| panic!("{target:?}: {error:?}"))
                .value;
            if target == DownstreamProtocol::Openai {
                assert_eq!(result.value, extended["data"]);
            }

            let mut malformed = extended.clone();
            malformed["data"]["choices"][0]["message"]["content"] =
                json!({"unexpected": "known content must keep its supported shape"});
            assert!(transformed(malformed, target).is_err());
        }
    }
    #[test]
    fn clinepass_invalid_envelopes_and_inner_errors_never_deliver_success() {
        let original = fixture();
        let mut missing_success = original.clone();
        missing_success.as_object_mut().unwrap().remove("success");
        let mut missing_data = original.clone();
        missing_data.as_object_mut().unwrap().remove("data");
        let mut cases = vec![missing_success, missing_data];
        for (path, value) in [
            ("/success", json!(false)),
            ("/success", json!(1)),
            ("/success", json!("true")),
            ("/data", json!(null)),
            ("/data", json!([])),
            ("/data/choices", json!([])),
            ("/data/choices/0/message/role", json!("user")),
            ("/data/choices/0/finish_reason", json!("error")),
        ] {
            let mut bad = original.clone();
            *bad.pointer_mut(path).unwrap() = value;
            cases.push(bad);
        }
        let mut error = original.clone();
        error["data"]["error"] = json!({"message":"PRIVATE_UPSTREAM_DETAIL"});
        cases.push(error);
        for bad in cases {
            for target in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ] {
                let err = transformed(bad.clone(), target).unwrap_err();
                assert!(!format!("{err:?}").contains("PRIVATE_UPSTREAM_DETAIL"));
                assert!(
                    super::super::response::transform_result_for_channel_api(
                        &crate::test_transform_context(),
                        bad.clone(),
                        &identity(),
                        target,
                        None
                    )
                    .is_err()
                );
            }
        }
        let inner = serde_json::to_string(&original["data"]).unwrap();
        for raw in [
            format!(r#"{{"success":false,"success":true,"data":{inner}}}"#),
            format!(r#"{{"success":true,"data":null,"data":{inner}}}"#),
        ] {
            assert!(unwrap_bytes(raw.as_bytes()).is_err());
        }
    }
    #[test]
    fn clinepass_missing_total_preserves_known_counters_and_missing_cache_stays_unknown() {
        let mut original = fixture();
        original["data"]["usage"]
            .as_object_mut()
            .unwrap()
            .remove("total_tokens");
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            assert_eq!(
                transformed(original.clone(), target)
                    .unwrap()
                    .value
                    .projection_usage
                    .unwrap()
                    .total_tokens,
                80
            );
        }
        original["data"]["usage"]
            .as_object_mut()
            .unwrap()
            .remove("prompt_tokens_details");
        let raw = serde_json::to_vec(&original).unwrap();
        let observed = super::super::channel_usage::observe_channel_generation_usage_bytes(
            unwrap_bytes(&raw).unwrap(),
            &identity(),
            true,
        )
        .unwrap()
        .unwrap();
        assert!(matches!(
            observed.meters().get(WireMeter::TokenUncachedInput),
            WireValue::Unavailable
        ));
        assert!(matches!(
            observed.meters().get(WireMeter::TokenCacheRead),
            WireValue::Unavailable
        ));
        assert!(
            matches!(observed.meters().get(WireMeter::TokenOutput),WireValue::Known {quantity,..} if quantity.get()==42)
        );
        let result = transformed(original.clone(), DownstreamProtocol::Openai)
            .unwrap()
            .value;
        assert_eq!(result.value, original["data"]);
        assert!(result.projection_usage.is_none());
    }
    #[test]
    fn clinepass_opaque_reasoning_stays_native_and_cannot_become_vendor_signed_state() {
        let mut original = fixture();
        original["data"]["choices"][0]["message"]["reasoning_details"] =
            json!([{"type":"reasoning.encrypted","data":"PRIVATE_OPAQUE_MARKER"}]);
        assert_eq!(
            transformed(original.clone(), DownstreamProtocol::Openai)
                .unwrap()
                .value
                .value,
            original["data"]
        );
        for target in [
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let err = transformed(original.clone(), target).unwrap_err();
            assert_eq!(err.reason_code, TransformReasonCode::UnsupportedReasoning);
            assert!(!format!("{err:?}").contains("PRIVATE_OPAQUE_MARKER"));
        }
    }
    #[test]
    fn ordinary_chat_responses_are_not_subject_to_the_clinepass_wrapper() {
        let original = fixture();
        let ordinary = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        };
        let raw = serde_json::to_vec(&original["data"]).unwrap();
        let result = super::super::response::transform_result_for_channel_api_bytes(
            &crate::test_transform_context(),
            &raw,
            &ordinary,
            DownstreamProtocol::Openai,
            None,
        )
        .unwrap()
        .value;
        assert_eq!(result.value, original["data"]);
        assert!(transformed(original["data"].clone(), DownstreamProtocol::Openai).is_err());
    }
}

#[cfg(test)]
mod tool_response_tests {
    use super::*;
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
    use serde_json::json;
    #[test]
    fn clinepass_non_stream_function_calls_reject_duplicate_or_invalid_refs_and_preserve_valid_business_arguments()
     {
        let identity = ChannelApiIdentity {
            channel_type: ChannelType::Clinepass,
            api_id: ChannelApiId::ChatCompletions,
        };
        let mut wrapped: Value = serde_json::from_str(include_str!(
            "testdata/channel_contracts/clinepass_non_stream_wrapped.json"
        ))
        .unwrap();
        wrapped["data"]["choices"][0]["finish_reason"] = json!("tool_calls");
        wrapped["data"]["choices"][0]["message"]["tool_calls"] = json!([
            {"id":"a","type":"function","function":{"name":"lookup","arguments":"{\"signature\":\"business\"}"}},
            {"id":"b","type":"function","function":{"name":"lookup","arguments":"{}"}}]);
        for target in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let output = super::super::response::transform_result_for_channel_api_bytes(
                &crate::test_transform_context(),
                &serde_json::to_vec(&wrapped).unwrap(),
                &identity,
                target,
                None,
            )
            .unwrap()
            .value;
            let body = serde_json::to_string(&output.value).unwrap();
            assert!(body.contains("business"));
            for (path, value) in [
                ("/data/choices/0/message/tool_calls/1/id", json!("a")),
                (
                    "/data/choices/0/message/tool_calls/0/function/arguments",
                    json!("[]"),
                ),
                (
                    "/data/choices/0/message/tool_calls/0/function/name",
                    json!(""),
                ),
            ] {
                let mut bad = wrapped.clone();
                *bad.pointer_mut(path).unwrap() = value;
                assert!(
                    super::super::response::transform_result_for_channel_api_bytes(
                        &crate::test_transform_context(),
                        &serde_json::to_vec(&bad).unwrap(),
                        &identity,
                        target,
                        None
                    )
                    .is_err()
                );
            }
        }
    }
}
