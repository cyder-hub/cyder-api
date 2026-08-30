use serde_json::Value;

use crate::SseEvent;
use crate::transform::response::ResponseApplicationOutcome;
use crate::transform::unified::{UnifiedChunkResponse, UnifiedResponse, UnifiedStreamEvent};
use cyder_domain::enums::DownstreamProtocol;

fn usable_identity(identity: Option<&str>) -> Option<&str> {
    identity.filter(|identity| !identity.is_empty())
}

pub(in crate::transform) fn apply_to_unified_response(
    response: &mut UnifiedResponse,
    downstream_protocol: DownstreamProtocol,
    application_outcome: ResponseApplicationOutcome,
    identity: Option<&str>,
) {
    let Some(identity) = usable_identity(identity) else {
        return;
    };
    if downstream_protocol != DownstreamProtocol::Gemini
        && application_outcome == ResponseApplicationOutcome::Success
    {
        response.model = Some(identity.to_owned());
    }
}

pub(in crate::transform) fn apply_to_unified_stream_events(
    events: &mut [UnifiedStreamEvent],
    downstream_protocol: DownstreamProtocol,
    identity: Option<&str>,
) {
    let Some(identity) = usable_identity(identity) else {
        return;
    };
    if downstream_protocol == DownstreamProtocol::Gemini {
        return;
    }
    for event in events {
        if let UnifiedStreamEvent::MessageStart { model, .. } = event {
            *model = Some(identity.to_owned());
        }
    }
}

pub(in crate::transform) fn apply_to_unified_chunk(
    chunk: &mut UnifiedChunkResponse,
    downstream_protocol: DownstreamProtocol,
    identity: Option<&str>,
) {
    let Some(identity) = usable_identity(identity) else {
        return;
    };
    if downstream_protocol != DownstreamProtocol::Gemini {
        chunk.model = Some(identity.to_owned());
    }
}

pub(in crate::transform) fn apply_to_same_wire_response(
    response: &mut Value,
    downstream_protocol: DownstreamProtocol,
    application_outcome: ResponseApplicationOutcome,
    identity: Option<&str>,
) -> bool {
    let Some(identity) = usable_identity(identity) else {
        return false;
    };
    if downstream_protocol == DownstreamProtocol::Gemini
        || application_outcome != ResponseApplicationOutcome::Success
    {
        return false;
    }
    replace_existing_string(response, "model", identity)
}

pub(in crate::transform) fn apply_to_same_wire_stream_event(
    mut event: SseEvent,
    downstream_protocol: DownstreamProtocol,
    identity: Option<&str>,
) -> SseEvent {
    let Some(identity) = usable_identity(identity) else {
        return event;
    };
    if downstream_protocol == DownstreamProtocol::Gemini || event.data == "[DONE]" {
        return event;
    }
    let Ok(mut payload) = serde_json::from_str::<Value>(&event.data) else {
        return event;
    };

    let changed = match downstream_protocol {
        DownstreamProtocol::Openai => replace_existing_string(&mut payload, "model", identity),
        DownstreamProtocol::Responses => payload
            .get_mut("response")
            .is_some_and(|response| replace_existing_string(response, "model", identity)),
        DownstreamProtocol::Anthropic => {
            if payload.get("type").and_then(Value::as_str) == Some("message_start") {
                payload
                    .get_mut("message")
                    .is_some_and(|message| replace_existing_string(message, "model", identity))
            } else {
                false
            }
        }
        DownstreamProtocol::Gemini => false,
    };

    if changed {
        event.data = serde_json::to_string(&payload)
            .expect("serde_json::Value serialization is structurally infallible");
    }
    event
}

fn replace_existing_string(value: &mut Value, field: &str, replacement: &str) -> bool {
    let Some(object) = value.as_object_mut() else {
        return false;
    };
    if !object.get(field).is_some_and(Value::is_string) {
        return false;
    }
    object.insert(field.to_owned(), Value::String(replacement.to_owned()));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StreamTransformer, transform_result_with_usage_and_public_model_identity};
    use cyder_domain::enums::UpstreamProtocol;
    use serde_json::json;

    fn openai_response() -> Value {
        json!({
            "id": "chatcmpl_identity",
            "object": "chat.completion",
            "created": 1,
            "model": "physical-openai",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "hello"},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        })
    }

    fn anthropic_response() -> Value {
        json!({
            "id": "msg_identity",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "text", "text": "hello"}],
            "model": "physical-anthropic",
            "stop_reason": "end_turn",
            "stop_sequence": null,
            "usage": {"input_tokens": 1, "output_tokens": 1}
        })
    }

    #[test]
    fn native_override_only_replaces_known_existing_model_fields() {
        for protocol in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
        ] {
            let mut response = json!({"model":"physical","choices":[]});
            assert!(apply_to_same_wire_response(
                &mut response,
                protocol,
                ResponseApplicationOutcome::Success,
                Some("public")
            ));
            assert_eq!(response["model"], "public");
        }

        let mut utility = json!({"data":[]});
        assert!(!apply_to_same_wire_response(
            &mut utility,
            DownstreamProtocol::Openai,
            ResponseApplicationOutcome::Success,
            Some("public")
        ));
        assert!(utility.get("model").is_none());

        let mut gemini = json!({"candidates":[]});
        assert!(!apply_to_same_wire_response(
            &mut gemini,
            DownstreamProtocol::Gemini,
            ResponseApplicationOutcome::Success,
            Some("public")
        ));
        assert!(gemini.get("model").is_none());
    }

    #[test]
    fn native_stream_override_is_protocol_scoped_and_preserves_extensions() {
        let cases = [
            (
                DownstreamProtocol::Openai,
                json!({"id":"chatcmpl_1","model":"physical","choices":[],"future":true}),
                "/model",
            ),
            (
                DownstreamProtocol::Responses,
                json!({"type":"response.created","response":{"id":"resp_1","model":"physical"},"future":true}),
                "/response/model",
            ),
            (
                DownstreamProtocol::Anthropic,
                json!({"type":"message_start","message":{"id":"msg_1","model":"physical"},"future":true}),
                "/message/model",
            ),
        ];

        for (protocol, payload, pointer) in cases {
            let transformed = apply_to_same_wire_stream_event(
                SseEvent {
                    data: payload.to_string(),
                    ..Default::default()
                },
                protocol,
                Some("public"),
            );
            let transformed: Value = serde_json::from_str(&transformed.data).unwrap();
            assert_eq!(transformed.pointer(pointer), Some(&json!("public")));
            assert_eq!(transformed["future"], true);
        }

        let gemini = SseEvent {
            data: json!({"candidates":[]}).to_string(),
            ..Default::default()
        };
        assert_eq!(
            apply_to_same_wire_stream_event(
                gemini.clone(),
                DownstreamProtocol::Gemini,
                Some("public")
            )
            .data,
            gemini.data
        );
    }

    #[test]
    fn finite_facade_applies_alias_after_decode_and_before_public_encoding() {
        let context = crate::test_transform_context();
        for downstream in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let output = transform_result_with_usage_and_public_model_identity(
                &context,
                openai_response(),
                UpstreamProtocol::Openai,
                downstream,
                Some("public-model"),
            )
            .unwrap_or_else(|failure| panic!("OpenAI -> {downstream:?}: {failure:?}"));

            if downstream == DownstreamProtocol::Gemini {
                assert!(output.value.value.get("model").is_none());
            } else {
                assert_eq!(output.value.value["model"], "public-model");
            }
            assert_eq!(
                output
                    .value
                    .projection_usage
                    .as_ref()
                    .map(|usage| usage.input_tokens),
                Some(1)
            );
        }

        let fourth_cross_wire = transform_result_with_usage_and_public_model_identity(
            &context,
            anthropic_response(),
            UpstreamProtocol::Anthropic,
            DownstreamProtocol::Openai,
            Some("public-model"),
        )
        .expect("Anthropic -> OpenAI identity projection");
        assert_eq!(fourth_cross_wire.value.value["model"], "public-model");
    }

    #[test]
    fn none_identity_preserves_same_wire_value_exactly() {
        let original = openai_response();
        let output = transform_result_with_usage_and_public_model_identity(
            &crate::test_transform_context(),
            original.clone(),
            UpstreamProtocol::Openai,
            DownstreamProtocol::Openai,
            None,
        )
        .expect("None identity must retain the direct contract");
        assert_eq!(output.value.value, original);
    }

    #[test]
    fn stream_facade_applies_alias_for_same_and_cross_wire_without_gemini_invention() {
        let context = crate::test_transform_context();
        let openai_chunk = json!({
            "id":"chatcmpl_identity",
            "object":"chat.completion.chunk",
            "created":1,
            "model":"physical-openai",
            "choices":[{"index":0,"delta":{"role":"assistant","content":"hello"}}]
        });

        for downstream in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let mut transformer = StreamTransformer::new_with_public_model_identity(
                &context,
                UpstreamProtocol::Openai,
                downstream,
                Some("public-model"),
            );
            let output = transformer
                .transform_event(SseEvent {
                    data: openai_chunk.to_string(),
                    ..Default::default()
                })
                .unwrap_or_else(|failure| panic!("OpenAI -> {downstream:?}: {failure:?}"));

            let payloads = output
                .value
                .events
                .iter()
                .map(|event| serde_json::from_str::<Value>(&event.data).unwrap())
                .collect::<Vec<_>>();
            match downstream {
                DownstreamProtocol::Openai => {
                    assert_eq!(payloads[0]["model"], "public-model");
                }
                DownstreamProtocol::Responses => {
                    assert!(payloads.iter().any(|payload| {
                        payload.pointer("/response/model") == Some(&json!("public-model"))
                    }));
                }
                DownstreamProtocol::Anthropic => {
                    assert!(payloads.iter().any(|payload| {
                        payload.pointer("/message/model") == Some(&json!("public-model"))
                    }));
                }
                DownstreamProtocol::Gemini => {
                    assert!(
                        payloads
                            .iter()
                            .all(|payload| payload.get("model").is_none())
                    );
                }
            }
        }

        let mut anthropic_to_openai = StreamTransformer::new_with_public_model_identity(
            &context,
            UpstreamProtocol::Anthropic,
            DownstreamProtocol::Openai,
            Some("public-model"),
        );
        let output = anthropic_to_openai
            .transform_event(SseEvent {
                event: Some("message_start".to_owned()),
                data: json!({
                    "type":"message_start",
                    "message":{
                        "id":"msg_identity","type":"message","role":"assistant",
                        "content":[],"model":"physical-anthropic",
                        "stop_reason":null,"stop_sequence":null,
                        "usage":{"input_tokens":1,"output_tokens":0}
                    }
                })
                .to_string(),
                ..Default::default()
            })
            .expect("Anthropic -> OpenAI stream identity projection");
        let payload: Value = serde_json::from_str(&output.value.events[0].data).unwrap();
        assert_eq!(payload["model"], "public-model");
    }
}
