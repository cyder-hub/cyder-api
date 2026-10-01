//! Explicit wire projection and bounded interleaved state, with synthetic text.
#[path = "../../domain/benches/support/measure.rs"]
mod measure;
use cyder_domain::{
    enums::{DownstreamProtocol, UpstreamProtocol},
    sensitive_content::*,
};
use cyder_transform::{
    SseEvent,
    sensitive_content::{
        JsonOutputMode, protect_request, restore_response_json,
        stream::{SensitiveStreamRestorer, StreamLimits},
    },
};
use serde_json::{Value, json};
use std::{hint::black_box, sync::Arc};
#[global_allocator]
static ALLOCATOR: measure::TrackingAllocator = measure::TrackingAllocator;
const ORIGINAL: &str = "synthetic-benchmark-original";
const TARGET: &str = "BENCHMARK_TARGET";
fn compiled(enabled: bool) -> CompiledPolicy {
    CompiledPolicy::compile(
        SensitivePolicy::from_draft(PolicyDraft {
            exact_rules: vec![ExactRuleDraft {
                id: None,
                enabled,
                action: RuleAction::Replace,
                original: ORIGINAL.into(),
                replacement: Replacement::Custom {
                    text: TARGET.into(),
                },
            }],
            ..Default::default()
        })
        .unwrap()
        .0,
    )
    .unwrap()
}
fn payload(protocol: UpstreamProtocol, text: &str) -> Value {
    match protocol {
        UpstreamProtocol::Openai => json!({"messages":[{"role":"user","content":text}]}),
        UpstreamProtocol::Responses => json!({"input":text}),
        UpstreamProtocol::Anthropic => json!({"messages":[{"role":"user","content":text}]}),
        UpstreamProtocol::Gemini => json!({"contents":[{"role":"user","parts":[{"text":text}]}]}),
    }
}
fn main() {
    let limits = TextLimits {
        max_input_bytes: 100 * 1024 * 1024,
        max_output_bytes: 100 * 1024 * 1024,
    };
    let mut results = Vec::new();
    for protocol in [
        UpstreamProtocol::Openai,
        UpstreamProtocol::Responses,
        UpstreamProtocol::Anthropic,
        UpstreamProtocol::Gemini,
    ] {
        for enabled in [false, true] {
            let policy = compiled(enabled);
            for cap in [1024, 1024 * 1024, 16 * 1024 * 1024, 100 * 1024 * 1024] {
                let wrapper = serde_json::to_vec(&payload(protocol, "")).unwrap().len();
                let input = "x".repeat(cap - wrapper);
                // No-hit/disabled calls cannot mutate it; input allocation is
                // excluded just as the ingress-decoded request already exists.
                let mut body = payload(protocol, &input);
                assert_eq!(serde_json::to_vec(&body).unwrap().len(), cap);
                results.push(measure::measure(
                    &format!("request-{protocol:?}-enabled-{enabled}"),
                    cap,
                    || {
                        let protected =
                            protect_request(protocol, &mut body, &policy, limits, || false)
                                .unwrap();
                        assert!(!protected.changed);
                        assert_eq!(protected.stats.replacements, 0);
                        black_box(protected);
                    },
                ));
            }
        }
    }
    let policy = compiled(true);
    let map = policy
        .protect(&[ORIGINAL], limits, || false)
        .unwrap()
        .restore_map;
    for hit in [false, true] {
        for size in [1024, 1024 * 1024, 16 * 1024 * 1024] {
            let mut text = "x".repeat(size);
            if hit {
                text.replace_range(..TARGET.len(), TARGET);
            }
            let raw=serde_json::to_vec(&json!({"choices":[{"message":{"content":text}}],"opaque":"\\u0061","usage":{"prompt_tokens":3}})).unwrap();
            results.push(measure::measure(
                &format!("response-byte-projection-hit-{hit}"),
                raw.len(),
                || {
                    let restored = restore_response_json(
                        DownstreamProtocol::Openai,
                        &raw,
                        &map,
                        JsonOutputMode::Plain,
                        limits,
                        || false,
                    )
                    .unwrap();
                    assert_eq!(restored.restorations, u64::from(hit));
                    assert_eq!(restored.body.is_some(), hit);
                    black_box(restored);
                },
            ));
        }
    }
    for units in [64, 1024] {
        for cancel in [false, true] {
            let events = (0..units)
                .map(|index| SseEvent {
                    data: json!({"choices":[{"index":index,"delta":{"content":"BENCHMARK_"}}]})
                        .to_string(),
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            results.push(measure::measure(&format!("interleaved-{units}-cancel-{cancel}"),units*TARGET.len(),|| {
                let map=Arc::new(policy.protect(&[ORIGINAL],limits,||false).unwrap().restore_map);
                let weak=Arc::downgrade(&map);
                let mut stream=SensitiveStreamRestorer::new(DownstreamProtocol::Openai,map,JsonOutputMode::Plain,StreamLimits{
                    line_limit_bytes:4*1024*1024,event_limit_bytes:8*1024*1024,buffer_limit_bytes:16*1024*1024,
                    frame_count_limit:100_000,upstream_body_limit_bytes:64*1024*1024,downstream_body_limit_bytes:64*1024*1024});
                for event in &events {black_box(stream.process_event(event.clone(),||false).unwrap());}
                assert_eq!(stream.active_units(),units);
                if cancel {stream.cancel();} else {
                    for index in 0..units {
                        black_box(stream.process_event(SseEvent{data:json!({"choices":[{"index":index,"delta":{"content":"TARGET"},"finish_reason":"stop"}]}).to_string(),..Default::default()},||false).unwrap());
                    }
                    black_box(stream.finish_source(||false).unwrap());
                    assert_eq!(stream.restorations(),units as u64);
                }
                assert_eq!(stream.active_units(),0);
                if cancel {assert_eq!(stream.buffered_bytes(),0);}
                drop(stream);
                assert!(weak.upgrade().is_none());
            }));
        }
    }
    println!("{}",serde_json::to_string_pretty(&json!({"environment":measure::environment(),"scope":"request projection, response byte projection and request-owned stream state; ingress/transport excluded", "results":results})).unwrap());
}
