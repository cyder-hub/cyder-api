use super::*;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

const CHANNELS: [ChannelType; 2] = [ChannelType::Openrouter, ChannelType::CommandCode];
const CROSS_WIRE: [DownstreamProtocol; 3] = [
    DownstreamProtocol::Anthropic,
    DownstreamProtocol::Responses,
    DownstreamProtocol::Gemini,
];

fn stream(channel: ChannelType, target: DownstreamProtocol) -> StreamTransformer {
    StreamTransformer::new_for_channel_api(
        &crate::test_transform_context(),
        &ChannelApiIdentity {
            channel_type: channel,
            api_id: ChannelApiId::ChatCompletions,
        },
        target,
        None,
    )
    .unwrap()
}

fn frame(delta: Value, finish: Option<&str>) -> SseEvent {
    sse(
        json!({"id":"gen-test","object":"chat.completion.chunk","created":1,"model":"upstream",
        "choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
        .to_string(),
    )
}

fn detail(text: &str) -> Value {
    json!({"type":"reasoning.text","text":text,"format":"unknown","index":0})
}

#[test]
fn chat_reasoning_first_semantic_frame_and_native_fields() {
    for channel in CHANNELS {
        for delta in [
            json!({"reasoning_content":" 中文"}),
            json!({"reasoning":" 中文"}),
            json!({"reasoning_details":[detail(" 中"), detail("文")]}),
            json!({"reasoning":" 中文","reasoning_details":[detail(" 中文")]}),
        ] {
            let mut stream = stream(channel, DownstreamProtocol::Openai);
            let frames = [
                (json!({"role":"assistant","content":""}), false),
                (
                    json!({"reasoning":" \n","reasoning_details":[detail(" \n")]}),
                    false,
                ),
                (json!({"reasoning_details":[]}), false),
                (
                    json!({"reasoning_details":[{"type":"reasoning.encrypted","data":"opaque"}]}),
                    false,
                ),
                (delta, true),
                (json!({"content":"answer"}), true),
                (
                    json!({"reasoning":"late","reasoning_details":[detail("late")]}),
                    true,
                ),
                (json!({"reasoning_content":"late"}), true),
            ];
            for (delta, meaningful) in frames {
                let event = frame(delta, None);
                let observed = stream.transform_event(event.clone()).unwrap().value;
                assert_eq!(observed.meaningful_output_observed, meaningful);
                assert_eq!(observed.events, [event]);
            }
        }
    }
}

#[test]
fn chat_reasoning_projects_one_delta_and_a_complete_stream() {
    for channel in CHANNELS {
        for target in CROSS_WIRE {
            for delta in [
                json!({"role":"assistant","reasoning_content":" 中文"}),
                json!({"reasoning":" 中文"}),
                json!({"reasoning_details":[detail(" 中"),detail("文")]}),
                json!({"reasoning_content":" 中文","reasoning":" 中文","reasoning_details":[detail(" 中文")]}),
            ] {
                let mut stream = stream(channel, target);
                let thought = stream.transform_event(frame(delta, None)).unwrap().value;
                assert!(thought.meaningful_output_observed);
                let mut events = thought.events;
                for event in [
                    frame(json!({"content":"answer"}), None),
                    frame(json!({}), Some("stop")),
                    sse("[DONE]"),
                ] {
                    events.extend(stream.transform_event(event).unwrap().value.events);
                }
                stream.validate_source_termination().unwrap();
                let frames: Vec<Value> = events
                    .iter()
                    .map(|event| serde_json::from_str(&event.data).unwrap())
                    .collect();
                let texts: Vec<&str> = frames
                    .iter()
                    .filter_map(|event| match target {
                        DownstreamProtocol::Anthropic => event.pointer("/delta/thinking")?.as_str(),
                        DownstreamProtocol::Responses
                            if event["type"] == "response.reasoning_summary_text.delta" =>
                        {
                            event["delta"].as_str()
                        }
                        DownstreamProtocol::Gemini => {
                            let part = event.pointer("/candidates/0/content/parts/0")?;
                            (part["thought"] == true)
                                .then(|| part["text"].as_str())
                                .flatten()
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(texts, [" 中文"], "{channel:?}/{target:?}");
                if target == DownstreamProtocol::Anthropic {
                    assert_eq!(frames[0]["type"], "message_start");
                    assert_eq!(frames.last().unwrap()["type"], "message_stop");
                }
                if target == DownstreamProtocol::Responses {
                    assert_eq!(frames[0]["type"], "response.created");
                    let last = frames.last().unwrap();
                    assert_eq!(last["type"], "response.completed");
                    let output = last["response"]["output"].as_array().unwrap();
                    assert!(
                        output
                            .iter()
                            .any(|item| item.pointer("/summary/0/text") == Some(&json!(" 中文")))
                    );
                    assert!(
                        output
                            .iter()
                            .any(|item| item.pointer("/content/0/text") == Some(&json!("answer")))
                    );
                }
            }
        }
    }
}

#[test]
fn chat_reasoning_conflicts_and_opaque_state_remain_native() {
    for channel in CHANNELS {
        for delta in [
            json!({"reasoning_content":"a","reasoning":"b"}),
            json!({"reasoning":"a","reasoning_details":[detail("b")]}),
            json!({"reasoning_details":[{"type":"reasoning.text","text":"a","signature":"bound"}]}),
            json!({"reasoning_details":[{"type":"reasoning.encrypted","data":"opaque"}]}),
            json!({"reasoning_details":[{"type":"reasoning.summary","summary":"summary"}]}),
        ] {
            let event = frame(delta, None);
            let observed = stream(channel, DownstreamProtocol::Openai)
                .transform_event(event.clone())
                .unwrap()
                .value;
            assert_eq!(observed.events, [event.clone()]);
            for target in CROSS_WIRE {
                let error = stream(channel, target)
                    .transform_event(event.clone())
                    .unwrap_err();
                assert_eq!(error.semantic_unit, TransformSemanticUnit::ReasoningContent);
            }
        }
    }
}
