use super::usage::WireUsageStreamReducer;
use super::*;
use crate::domain::usage::{
    UsageDetail, UsageEvidenceSource, UsageIssueReason, UsageMeter, UsageValue,
};
use crate::schema::enum_def::{DownstreamProtocol, UpstreamProtocol};
use crate::transform::providers::{anthropic, openai, responses};
use crate::transform::unified::*;
use crate::transform::{
    TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
    TransformReasonCode, TransformSemanticUnit,
};
use crate::utils::sse::SseEvent;
use serde_json::{Value, json};

const STREAM_DIAGNOSTIC_WINDOW: usize = 32;

fn sse(data: impl Into<String>) -> SseEvent {
    SseEvent {
        data: data.into(),
        ..Default::default()
    }
}

fn take_usage(
    transformer: &mut StreamTransformer,
    usage_required: bool,
) -> crate::domain::usage::UsageObservation {
    transformer
        .observe_usage_fact(usage_required)
        .expect("strict stream Usage observation must be valid")
        .expect("strict stream Usage observation must be present")
}

fn responses_response_value(
    status: &str,
    output: Value,
    error: Value,
    incomplete_reason: Option<&str>,
) -> Value {
    json!({
        "id": "resp_portable",
        "object": "response",
        "created_at": 1,
        "completed_at": if status == "completed" { json!(1) } else { Value::Null },
        "status": status,
        "incomplete_details": incomplete_reason.map(|reason| json!({"reason": reason})),
        "model": "responses-model",
        "output": output,
        "error": error,
        "store": false,
        "background": false
    })
}

fn responses_event(event_type: &str, sequence_number: Option<u64>, mut fields: Value) -> SseEvent {
    fields["type"] = json!(event_type);
    if let Some(sequence_number) = sequence_number {
        fields["sequence_number"] = json!(sequence_number);
    }
    sse(fields.to_string())
}

fn anthropic_event(event_type: &str, mut fields: Value) -> SseEvent {
    fields["type"] = json!(event_type);
    SseEvent {
        event: Some(event_type.to_string()),
        data: fields.to_string(),
        ..Default::default()
    }
}

fn anthropic_message_start() -> SseEvent {
    anthropic_event(
        "message_start",
        json!({
            "message": {
                "id": "msg_state_machine",
                "type": "message",
                "role": "assistant",
                "content": [],
                "model": "claude-test",
                "stop_reason": null,
                "stop_sequence": null,
                "usage": {"input_tokens": 3, "output_tokens": 0}
            }
        }),
    )
}

fn assert_anthropic_lifecycle_failure(events: Vec<SseEvent>) {
    let mut transformer =
        StreamTransformer::new(UpstreamProtocol::Anthropic, DownstreamProtocol::Anthropic);
    let mut events = events;
    let failure_event = events.pop().expect("failure fixture event");
    for event in events {
        transformer
            .transform_event(event)
            .expect("fixture prefix must be a legal Anthropic stream");
    }
    let failure = transformer
        .transform_event(failure_event)
        .expect_err("illegal Anthropic lifecycle must fail");
    assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
    assert_eq!(failure.phase, TransformPhase::StreamDecode);
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::InvalidProtocolShape
    );
}

fn load_sse_fixture(raw: &str) -> Vec<SseEvent> {
    serde_json::from_str(raw).expect("valid SSE fixture")
}

fn replay_fixture_through_transformer(
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    fixture: &[SseEvent],
) -> Vec<SseEvent> {
    let mut transformer = StreamTransformer::new(upstream_protocol, downstream_protocol);
    fixture
        .iter()
        .flat_map(|event| {
            transformer
                .transform_event(event.clone())
                .expect("fixture event transform must succeed")
                .value
        })
        .collect()
}

#[path = "anthropic.rs"]
mod anthropic_cases;
#[path = "common.rs"]
mod common_cases;
#[path = "gemini.rs"]
mod gemini_cases;
#[path = "openai.rs"]
mod openai_cases;
#[path = "responses.rs"]
mod responses_cases;
