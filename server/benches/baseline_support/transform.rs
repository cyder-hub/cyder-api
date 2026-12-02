use crate::{Job, save, summary};
use cyder_domain::{
    enums::{DownstreamProtocol as Down, UpstreamProtocol as Up},
    sensitive_content::*,
};
use cyder_transform::{
    SseEvent, StreamTransformer, TransformContext, sensitive_content::protect_request,
    transform_request_data, transform_result,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{hint::black_box, sync::Arc, time::Instant};

pub fn upstream(name: &str) -> Up {
    match name {
        "openai" => Up::Openai,
        "responses" => Up::Responses,
        "anthropic" => Up::Anthropic,
        "gemini" => Up::Gemini,
        _ => panic!("protocol"),
    }
}
pub fn downstream(name: &str) -> Down {
    match name {
        "openai" => Down::Openai,
        "responses" => Down::Responses,
        "anthropic" => Down::Anthropic,
        "gemini" => Down::Gemini,
        _ => panic!("protocol"),
    }
}
fn replace(value: &mut Value, needle: &str, replacement: &str) -> usize {
    match value {
        Value::String(s) if s == needle => {
            *s = replacement.into();
            1
        }
        Value::Array(a) => a.iter_mut().map(|v| replace(v, needle, replacement)).sum(),
        Value::Object(m) => m
            .values_mut()
            .map(|v| replace(v, needle, replacement))
            .sum(),
        _ => 0,
    }
}
fn request(
    context: &TransformContext,
    from: &str,
    to: &str,
    bytes: usize,
    sensitive: Option<&str>,
) -> Value {
    let mut seed = if sensitive.is_some() {
        json!({"model":"benchmark","messages":[{"role":"user","content":"BENCH_FILL"}]})
    } else {
        json!({"model":"benchmark","max_tokens":64,"messages":[
            {"role":"user","content":[{"type":"text","text":"BENCH_FILL"},{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=","detail":"low"}}]},
            {"role":"assistant","content":"example","reasoning_content":"fixed reasoning","tool_calls":[{"id":"call_bench","type":"function","function":{"name":"bench_tool","arguments":"{\"x\":1}"}}]},
            {"role":"tool","tool_call_id":"call_bench","content":"fixed tool result"}
        ],"tools":[{"type":"function","function":{"name":"bench_tool","parameters":{"type":"object","properties":{"x":{"type":"integer"}}}}}]})
    };
    if sensitive.is_none() && (from == "anthropic" || to == "anthropic") {
        seed["messages"][1]
            .as_object_mut()
            .unwrap()
            .remove("reasoning_content");
    }
    if sensitive.is_none() && (from == "gemini" || to == "gemini") {
        seed["messages"].as_array_mut().unwrap().truncate(1);
    }
    let mut fixture = transform_request_data(context, seed, Down::Openai, upstream(from), false)
        .unwrap()
        .value;
    let before = serde_json::to_vec(&fixture).unwrap().len();
    assert!(
        before <= bytes,
        "legal {from} request requires {before} bytes"
    );
    let mut filler = "A".repeat(bytes - before + "BENCH_FILL".len());
    if sensitive == Some("hit") {
        let at = 32;
        filler.replace_range(at..at + "BENCH_SECRET_MARKER".len(), "BENCH_SECRET_MARKER");
    }
    assert_eq!(replace(&mut fixture, "BENCH_FILL", &filler), 1);
    assert_eq!(serde_json::to_vec(&fixture).unwrap().len(), bytes);
    fixture
}
fn response(context: &TransformContext, from: &str, bytes: usize) -> Value {
    let seed = json!({"id":"chatcmpl-benchmark","object":"chat.completion","created":1,"model":"benchmark",
        "choices":[{"index":0,"message":{"role":"assistant","content":"BENCH_FILL","reasoning_content":"fixed reasoning",
            "tool_calls":[{"id":"call_bench","type":"function","function":{"name":"bench_tool","arguments":"{\"x\":1}"}}]},"finish_reason":"tool_calls"}],
        "usage":{"prompt_tokens":10,"completion_tokens":20,"total_tokens":30}});
    let mut fixture = transform_result(context, seed, Up::Openai, downstream(from))
        .unwrap()
        .value
        .0;
    let before = serde_json::to_vec(&fixture).unwrap().len();
    assert!(before <= bytes);
    assert_eq!(
        replace(
            &mut fixture,
            "BENCH_FILL",
            &"A".repeat(bytes - before + "BENCH_FILL".len())
        ),
        1
    );
    assert_eq!(serde_json::to_vec(&fixture).unwrap().len(), bytes);
    fixture
}
fn responses_stream(context: &TransformContext) -> Vec<SseEvent> {
    let seed = json!({"id":"b","object":"chat.completion","created":1,"model":"benchmark","choices":[{"index":0,"message":{"role":"assistant","content":"fixed text","tool_calls":[{"id":"c","type":"function","function":{"name":"b","arguments":"{}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":20,"total_tokens":30}});
    let final_response = transform_result(context, seed, Up::Openai, Down::Responses)
        .unwrap()
        .value
        .0;
    let message = final_response["output"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "message")
        .unwrap()
        .clone();
    let function = final_response["output"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "function_call")
        .unwrap()
        .clone();
    let message_id = message["id"].as_str().unwrap();
    let function_id = function["id"].as_str().unwrap();
    let mut in_progress = final_response.clone();
    in_progress["status"] = json!("in_progress");
    in_progress["output"] = json!([]);
    in_progress["usage"] = Value::Null;
    let mut message_added = message.clone();
    message_added["status"] = json!("in_progress");
    message_added["content"] = json!([]);
    let mut function_added = function.clone();
    function_added["status"] = json!("in_progress");
    function_added["arguments"] = json!("");
    let part = json!({"type":"output_text","text":"fixed text","annotations":[],"logprobs":[]});
    let mut empty = part.clone();
    empty["text"] = json!("");
    let values = vec![
        json!({"type":"response.created","response":in_progress}),
        json!({"type":"response.output_item.added","output_index":0,"item":message_added}),
        json!({"type":"response.content_part.added","output_index":0,"item_id":message_id,"content_index":0,"part":empty}),
        json!({"type":"response.output_text.delta","output_index":0,"item_id":message_id,"content_index":0,"delta":"fixed text"}),
        json!({"type":"response.output_text.done","output_index":0,"item_id":message_id,"content_index":0,"text":"fixed text"}),
        json!({"type":"response.content_part.done","output_index":0,"item_id":message_id,"content_index":0,"part":part}),
        json!({"type":"response.output_item.done","output_index":0,"item":message}),
        json!({"type":"response.output_item.added","output_index":1,"item":function_added}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"item_id":function_id,"delta":"{}"}),
        json!({"type":"response.function_call_arguments.done","output_index":1,"item_id":function_id,"call_id":"c","arguments":"{}"}),
        json!({"type":"response.output_item.done","output_index":1,"item":function}),
        json!({"type":"response.completed","response":final_response}),
    ];
    values
        .into_iter()
        .enumerate()
        .map(|(i, mut value)| {
            value["sequence_number"] = json!(i);
            SseEvent {
                data: value.to_string(),
                ..Default::default()
            }
        })
        .collect()
}
fn stream(context: &TransformContext, from: &str, to: &str, bytes: usize) -> Vec<SseEvent> {
    // Encode the current IR through the public stream facade; no saved golden input.
    let mut seed = vec![
        json!({"id":"bench","model":"benchmark","choices":[{"index":0,"delta":{"role":"assistant","content":"fixed text"},"finish_reason":null}]}),
        json!({"id":"bench","model":"benchmark","choices":[{"index":0,"delta":{"reasoning_content":"fixed reasoning"},"finish_reason":null}]}),
        json!({"id":"bench","model":"benchmark","choices":[{"index":0,"delta":{"tool_calls":[{"index":2,"id":"call_bench","type":"function","function":{"name":"bench_tool","arguments":"{\"x\":1}"}}]},"finish_reason":null}]}),
        json!({"id":"bench","model":"benchmark","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":20,"total_tokens":30}}),
    ];
    seed.swap(0, 1);
    seed.insert(0,json!({"id":"bench","model":"benchmark","choices":[{"index":0,"delta":{"role":"assistant"}}]}));
    if to == "anthropic" && from != "anthropic" {
        seed.retain(|v| {
            v["choices"][0]["delta"]["reasoning_content"].is_null()
                && v["choices"][0]["delta"]["content"].is_null()
        });
        for value in &mut seed {
            if value["choices"][0]["delta"]["tool_calls"].is_array() {
                value["choices"][0]["delta"]["tool_calls"][0]["index"] = json!(0);
            }
        }
    }
    for value in &mut seed {
        value["object"] = json!("chat.completion.chunk");
        value["created"] = json!(1);
        replace(value, "fixed reasoning", "reasoning");
    }
    let mut encoder = StreamTransformer::new(context, Up::Openai, downstream(from));
    let mut fixture = vec![];
    for data in seed
        .into_iter()
        .map(|v| v.to_string())
        .chain(std::iter::once("[DONE]".into()))
    {
        fixture.extend(
            encoder
                .transform_event(SseEvent {
                    data,
                    ..Default::default()
                })
                .unwrap()
                .value
                .events,
        );
    }
    fixture.extend(encoder.finalize_source_eof_events().unwrap().value);
    if from == "responses" {
        fixture = responses_stream(context);
    }
    if from == "anthropic" {
        // The generic chat target rejects the signed-thought item lifecycle before a message.
        // Use its legal text/tool projection; preserve that limitation in the fixture manifest.
        fixture=vec![
            json!({"type":"message_start","message":{"id":"b","type":"message","role":"assistant","model":"b","content":[]}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"fixed text"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"c","name":"b","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"input_tokens":10,"output_tokens":20}}),
            json!({"type":"message_stop"}),
        ].into_iter().map(|data|SseEvent{data:data.to_string(),..Default::default()}).collect();
    }
    // The source decoder accepts payload type tags; omit the duplicate optional SSE event field.
    for frame in &mut fixture {
        frame.event = None;
    }
    let before: usize = fixture.iter().map(|e| e.to_bytes().len()).sum();
    assert!(
        before <= bytes,
        "legal {from} stream requires {before} bytes; target {bytes}"
    );
    // JSON whitespace is semantic-free fixed ASCII wire padding. Keep final snapshots consistent.
    let first = fixture
        .iter_mut()
        .find(|e| e.data.starts_with('{'))
        .unwrap();
    first.data.push_str(&" ".repeat(bytes - before));
    assert_eq!(
        fixture.iter().map(|e| e.to_bytes().len()).sum::<usize>(),
        bytes
    );
    fixture
}
fn policy(enabled: bool) -> CompiledPolicy {
    CompiledPolicy::compile(
        SensitivePolicy::from_draft(PolicyDraft {
            exact_rules: vec![ExactRuleDraft {
                id: None,
                enabled,
                action: RuleAction::Replace,
                original: "BENCH_SECRET_MARKER".into(),
                replacement: Replacement::default(),
            }],
            ..Default::default()
        })
        .unwrap()
        .0,
    )
    .unwrap()
}
pub async fn run(job: &Job) -> Result<Value, String> {
    let context = TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
    let mut results = vec![];
    for (ordinal, s) in job.scenarios.iter().enumerate() {
        crate::begin_scenario(job, &results, s);
        let prep = Instant::now();
        let p = &s.parameters;
        let bytes = p["bytes"].as_u64().unwrap() as usize;
        let from = p["from"].as_str().unwrap();
        let to = p["to"].as_str().unwrap();
        let phase = p["phase"].as_str().unwrap();
        let sensitive = p["sensitive"].as_str();
        let input = if phase == "request" {
            Some(request(&context, from, to, bytes, sensitive))
        } else if phase == "response" {
            Some(response(&context, from, bytes))
        } else {
            None
        };
        let events = if phase == "stream" {
            stream(&context, from, to, bytes)
        } else {
            vec![]
        };
        let policy = sensitive.map(|state| policy(state != "off"));
        let run = || -> Value {
            if let Some(policy) = &policy {
                let mut payload = input.as_ref().unwrap().clone();
                let protected = protect_request(
                    Up::Openai,
                    &mut payload,
                    policy,
                    TextLimits {
                        max_input_bytes: 2 * 1048576,
                        max_output_bytes: 2 * 1048576,
                    },
                    || false,
                )
                .unwrap();
                assert_eq!(protected.changed, sensitive == Some("hit"));
                if sensitive == Some("hit") {
                    assert!(!payload.to_string().contains("BENCH_SECRET_MARKER"));
                }
                payload
            } else if phase == "request" {
                transform_request_data(
                    &context,
                    input.as_ref().unwrap().clone(),
                    downstream(from),
                    upstream(to),
                    false,
                )
                .unwrap()
                .value
            } else if phase == "response" {
                transform_result(
                    &context,
                    input.as_ref().unwrap().clone(),
                    upstream(from),
                    downstream(to),
                )
                .unwrap()
                .value
                .0
            } else {
                let mut transformer =
                    StreamTransformer::new(&context, upstream(from), downstream(to));
                let mut output = vec![];
                for (index, event) in events.iter().enumerate() {
                    output.extend(
                        transformer
                            .transform_event(event.clone())
                            .unwrap_or_else(|e| {
                                panic!(
                                    "fixture stream {from}->{to} frame {index}: {:?}/{:?}/{:?}",
                                    e.origin, e.semantic_unit, e.reason_code
                                )
                            })
                            .value
                            .events,
                    );
                }
                transformer.validate_source_termination().unwrap();
                output.extend(transformer.finalize_source_eof_events().unwrap().value);
                serde_json::to_value(output).unwrap()
            }
        };
        let fixture_path = job.output.join(format!("fixture-{ordinal}.json"));
        let fixture = if let Some(input) = &input {
            input.clone()
        } else {
            serde_json::to_value(&events).unwrap()
        };
        save(&fixture_path, &fixture);
        let projected = run();
        assert!(!projected.is_null());
        if phase == "request" && sensitive.is_none() {
            let encoded = projected.to_string();
            assert!(encoded.contains("bench_tool"));
            assert!(encoded.contains("iVBORw0KGgo"));
        }
        let fixture_hash = format!(
            "{:x}",
            Sha256::digest(std::fs::read(&fixture_path).unwrap())
        );
        let preparation_ns = prep.elapsed().as_nanos();
        let (warmup, count, operations) = if job.check() {
            (0, 1, 1)
        } else {
            (
                5,
                30,
                if bytes == 1024 {
                    1000
                } else if bytes == 65536 {
                    100
                } else {
                    10
                },
            )
        };
        let mut samples = vec![];
        for i in 0..warmup + count {
            let start = Instant::now();
            for _ in 0..operations {
                black_box(run());
            }
            samples.push(json!({"index":i,"phase":if i<warmup{"warmup"}else{"sample"},"status":"success","elapsed_ns":start.elapsed().as_nanos(),"operations":operations,"unit":"batch_ns"}));
            crate::retain_sample(job, s, samples.last().unwrap());
        }
        results.push(json!({"id":s.id,"status":"completed","preparation_ns":preparation_ns,"fixture":{"file":fixture_path.file_name().unwrap().to_string_lossy(),"sha256":fixture_hash,"entry_utf8_bytes":bytes,
            "stream_wire_bytes":if events.is_empty(){None}else{Some(events.iter().map(|e|e.to_bytes().len()).sum::<usize>())},"stream_chunk_bytes":events.iter().map(|e|e.to_bytes().len()).collect::<Vec<_>>(),
            "stream_padding":"fixed ASCII JSON whitespace; generated snapshots retained", "construction":if from=="responses" && phase=="stream"{"fresh native Responses lifecycle around current nonstream encoder items, validated through public IR facade"}else if from=="anthropic" && phase=="stream"{"fresh native text/tool frames, validated through current public IR facade"}else{"fixed synthetic OpenAI source -> public facade -> current IR -> current source encoder"},
            "projection_limits":["images occur in request fixtures only", "Anthropic request directions omit unsigned reasoning", "Gemini request directions omit assistant tool continuations requiring a thought signature, while retaining the user image and tool declaration", "cross-wire streams to Anthropic use legal tool-only output; other Anthropic streams use fresh text/tool frames without unsigned thought", "Responses streams use native lifecycle envelopes around items from the current response encoder"],"projected_output":projected},
            "oracle":{"passed":true,"exact_entry_size":true,"legal_current_projection":true,"sensitive_changed":sensitive==Some("hit")},"samples":samples,"summary":summary(&samples,"batch")}));
        save(
            job.output.join("results.json"),
            &json!({"scenarios":results}),
        );
    }
    Ok(json!({"scenarios":results}))
}
