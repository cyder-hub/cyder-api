use super::*;
use crate::domain::cost::rating::ReportedCostState;
use serde_json::json;

fn openrouter() -> ReportedCostProfile {
    ReportedCostProfile::OpenrouterUsageCostUsd
}

fn event(value: Value) -> SseEvent {
    SseEvent {
        data: serde_json::to_string(&value).unwrap(),
        ..Default::default()
    }
}

#[test]
fn none_never_interprets_same_named_fields_and_non_stream_is_side_effect_free() {
    let body = br#"{"usage":{"cost":1.25,"cost_details":{"z":2,"a":1}}}"#;
    let before = body.to_vec();
    let evidence = observe_non_stream_body(ReportedCostProfile::None, body, 10);
    assert_eq!(body, before.as_slice());
    assert_eq!(evidence.profile(), ReportedCostProfile::None);
    assert_eq!(evidence.state(), ReportedCostState::Absent);
    assert!(evidence.raw_scalar().is_none());
    assert!(evidence.details().is_none());
}

#[test]
fn non_stream_observer_covers_reported_absent_invalid_overflow_and_bounded_details() {
    let reported = observe_non_stream_body(
        openrouter(),
        br#"{"usage":{"cost":1.2500,"cost_details":{"z":2,"a":1}}}"#,
        11,
    );
    assert_eq!(reported.state(), ReportedCostState::Reported);
    assert_eq!(reported.raw_scalar(), Some("1.25"));
    assert_eq!(reported.amount().unwrap().amount_picos(), 1_250_000_000_000);
    assert_eq!(reported.details().unwrap().json(), r#"{"a":1,"z":2}"#);
    assert_eq!(
        reported.details().unwrap().sha256(),
        RatingFingerprint::from_bytes(Sha256::digest(br#"{"a":1,"z":2}"#).into())
    );

    let absent = observe_non_stream_body(openrouter(), br#"{"usage":{"total_tokens":2}}"#, 12);
    assert_eq!(absent.state(), ReportedCostState::Absent);

    for (body, error_code) in [
        (r#"{"usage":{"cost":"1.2"}}"#, "INVALID_COST_TYPE"),
        (r#"{"usage":{"cost":-1}}"#, "NEGATIVE_COST"),
        (
            r#"{"usage":{"cost":0.0000000000001}}"#,
            "COST_PRECISION_EXCEEDED",
        ),
        (
            r#"{"usage":{"cost":9223372.036854775808}}"#,
            "COST_OVERFLOW",
        ),
        (r#"{"usage":[]}"#, INVALID_USAGE_SHAPE),
    ] {
        let evidence = observe_non_stream_body(openrouter(), body.as_bytes(), 13);
        assert_eq!(evidence.state(), ReportedCostState::Invalid, "{body}");
        assert_eq!(evidence.error_code(), Some(error_code), "{body}");
    }

    let large = json!({"usage": {
        "cost": 1,
        "cost_details": {"safe": "x".repeat(MAX_REPORTED_COST_DETAILS_BYTES + 1)}
    }});
    let evidence = observe_non_stream_body(
        openrouter(),
        serde_json::to_string(&large).unwrap().as_bytes(),
        14,
    );
    let details = evidence.details().unwrap();
    assert_eq!(details.json(), TRUNCATED_DETAILS_JSON);
    assert!(details.truncated());
    assert!(details.original_size_bytes() > MAX_REPORTED_COST_DETAILS_BYTES as i64);
    assert_eq!(details.sha256().as_hex().len(), 64);
}

#[test]
fn stream_reducer_reads_only_terminal_choice_or_empty_choice_usage() {
    let mut final_choice = ReportedCostStreamReducer::new(openrouter());
    assert!(!final_choice.observe_event(
        &event(json!({
            "choices": [{"delta": {"content": "x"}, "finish_reason": null}],
            "usage": {"cost": 9}
        })),
        20,
    ));
    assert!(final_choice.observe_event(
        &event(json!({
            "choices": [{"delta": {}, "finish_reason": "stop"}],
            "usage": {"cost": 1.5}
        })),
        21,
    ));
    let evidence = final_choice.take_observation(false, 22).unwrap();
    assert_eq!(evidence.raw_scalar(), Some("1.5"));
    assert!(final_choice.take_observation(true, 23).is_none());

    let mut empty_choices = ReportedCostStreamReducer::new(openrouter());
    assert!(empty_choices.observe_event(&event(json!({"choices": [], "usage": {"cost": 2}})), 24,));
    assert_eq!(
        empty_choices
            .take_observation(true, 25)
            .unwrap()
            .raw_scalar(),
        Some("2")
    );
}

#[test]
fn stream_done_eof_malformed_and_cancel_without_terminal_are_absent() {
    for event_data in [None, Some("{ malformed"), Some("[DONE]")] {
        let mut reducer = ReportedCostStreamReducer::new(openrouter());
        if let Some(data) = event_data {
            reducer.observe_event(
                &SseEvent {
                    data: data.to_string(),
                    ..Default::default()
                },
                30,
            );
        }
        assert!(reducer.take_observation(false, 31).is_none());
        assert_eq!(
            reducer.take_observation(true, 32).unwrap().state(),
            ReportedCostState::Absent
        );
    }
}

#[test]
fn stream_observer_does_not_change_same_wire_or_cross_wire_events() {
    use crate::schema::enum_def::{DownstreamProtocol, UpstreamProtocol};
    use crate::transform::StreamTransformer;

    let terminal = event(json!({
        "id": "chatcmpl-safe",
        "object": "chat.completion.chunk",
        "created": 1,
        "model": "model",
        "choices": [],
        "usage": {
            "prompt_tokens": 1,
            "completion_tokens": 2,
            "total_tokens": 3,
            "cost": 0.25
        }
    }));
    for downstream in [DownstreamProtocol::Openai, DownstreamProtocol::Anthropic] {
        let mut baseline = StreamTransformer::new(UpstreamProtocol::Openai, downstream);
        let expected = baseline
            .transform_event(terminal.clone())
            .expect("baseline terminal should transform")
            .value
            .events;

        let mut observed = StreamTransformer::new(UpstreamProtocol::Openai, downstream);
        assert!(observed.enable_reported_cost_observation(openrouter()));
        let actual = observed
            .transform_event(terminal.clone())
            .expect("observed terminal should transform")
            .value
            .events;
        assert_eq!(actual, expected);
        assert_eq!(
            observed
                .take_reported_cost_observation(false, 40)
                .unwrap()
                .raw_scalar(),
            Some("0.25")
        );
    }
}
