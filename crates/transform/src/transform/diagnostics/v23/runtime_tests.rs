use super::*;
use crate::{TransformDiagnosticCollector, merge_transform_summaries};
use cyder_domain::enums::{DownstreamProtocol as D, UpstreamProtocol as U};
use cyder_domain::request_evidence::TransformSemanticUnit;
use serde_json::{Value, json};

fn request(protocol: D) -> Value {
    match protocol {
        D::Openai => {
            json!({"model":"m","messages":[{"role":"user","content":"hello"}],"max_tokens":16})
        }
        D::Responses => json!({"model":"m","input":"hello","max_output_tokens":16,"store":false}),
        D::Anthropic => {
            json!({"model":"m","messages":[{"role":"user","content":"hello"}],"max_tokens":16})
        }
        D::Gemini => {
            json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}],"generationConfig":{"maxOutputTokens":16}})
        }
    }
}

fn response(protocol: U) -> Value {
    match protocol {
        U::Openai => {
            json!({"id":"chat-1","object":"chat.completion","created":1,"model":"m","choices":[{"index":0,"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}]})
        }
        U::Responses => {
            json!({"id":"resp-1","object":"response","created_at":1,"status":"completed","model":"m","output":[{"type":"message","id":"msg-1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"hello","annotations":[]}]}],"store":false})
        }
        U::Anthropic => {
            json!({"id":"msg-1","type":"message","role":"assistant","model":"m","content":[{"type":"text","text":"hello"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}})
        }
        U::Gemini => {
            json!({"responseId":"gemini-1","modelVersion":"m","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"hello"}]},"finishReason":"STOP"}]})
        }
    }
}

#[test]
fn actual_four_by_four_request_and_response_paths_report_independent_results() {
    for (downstream, same) in [
        (D::Openai, U::Openai),
        (D::Responses, U::Responses),
        (D::Anthropic, U::Anthropic),
        (D::Gemini, U::Gemini),
    ] {
        for upstream in [U::Openai, U::Responses, U::Anthropic, U::Gemini] {
            let expected = if upstream == same {
                TransformStatusV23::Passthrough
            } else {
                TransformStatusV23::Converted
            };
            let request = crate::transform_request_data(
                &crate::test_transform_context(),
                request(downstream),
                downstream,
                upstream,
                false,
            )
            .unwrap_or_else(|e| panic!("request {downstream:?}->{upstream:?}: {e:?}"));
            assert_eq!(
                request
                    .summary
                    .collector_v23(TransformSideV23::Request)
                    .status(),
                expected,
                "request {downstream:?}->{upstream:?}"
            );
            assert!(
                !request
                    .summary
                    .collector_v23(TransformSideV23::Response)
                    .has_run_fact()
            );
            let response = crate::transform_result_with_usage(
                &crate::test_transform_context(),
                response(upstream),
                upstream,
                downstream,
            )
            .unwrap_or_else(|e| panic!("response {upstream:?}->{downstream:?}: {e:?}"));
            let captured = response
                .summary
                .collector_v23(TransformSideV23::Response)
                .clone()
                .finish();
            // These existing codecs explicitly discard nonportable provider/ID/time metadata.
            let response_expected = if upstream == same {
                TransformStatusV23::Passthrough
            } else if upstream == U::Anthropic || matches!(downstream, D::Anthropic | D::Gemini) {
                TransformStatusV23::Lossy
            } else {
                TransformStatusV23::Converted
            };
            assert_eq!(
                captured.status, response_expected,
                "response {upstream:?}->{downstream:?}: {captured:?}"
            );
            if response_expected == TransformStatusV23::Lossy {
                assert!(captured.diagnostic.events.iter().any(|e| matches!(
                    e.semantic_object,
                    TransformSemanticUnit::Metadata | TransformSemanticUnit::Model
                ) && e.action
                    == TransformEventActionV23::Drop
                    && e.impact == TransformEventImpactV23::SemanticLoss));
            }
            assert!(
                !response
                    .summary
                    .collector_v23(TransformSideV23::Request)
                    .has_run_fact()
            );
        }
    }
}

#[test]
fn actual_anthropic_default_is_captured_once_with_its_closed_value() {
    let transformed = crate::transform_request_data(
        &crate::test_transform_context(),
        json!({"model":"m","messages":[{"role":"user","content":"private-prompt"}]}),
        D::Openai,
        U::Anthropic,
        false,
    )
    .unwrap();
    assert_eq!(transformed.value["max_tokens"], 4096);
    let collected = transformed
        .summary
        .collector_v23(TransformSideV23::Request)
        .clone()
        .finish();
    assert_eq!(collected.status, TransformStatusV23::Converted);
    let defaults: Vec<_> = collected
        .diagnostic
        .events
        .iter()
        .filter(|e| e.reason_code == TransformReasonCode::SyntheticAnthropicMaxTokens)
        .collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].occurrence_count.get(), 1);
    assert_eq!(defaults[0].parameters.default_max_tokens, Some(4096));
    assert!(
        !serde_json::to_string(&collected.diagnostic)
            .unwrap()
            .contains("private-prompt")
    );
}

#[test]
fn actual_passthrough_observation_failure_preserves_bytes_and_status() {
    let body = json!({"opaque":"private-body","usage":{"bad":true}});
    let transformed = crate::transform_result_with_usage(
        &crate::test_transform_context(),
        body.clone(),
        U::Openai,
        D::Openai,
    )
    .unwrap();
    assert_eq!(transformed.value.value, body);
    let collected = transformed
        .summary
        .collector_v23(TransformSideV23::Response)
        .clone()
        .finish();
    assert_eq!(collected.status, TransformStatusV23::Passthrough);
    assert_eq!(
        collected.diagnostic.unavailable_reason,
        Some(DiagnosticUnavailableReasonV23::ObservationFailed)
    );
    assert!(
        collected
            .diagnostic
            .events
            .iter()
            .all(|e| e.impact == TransformEventImpactV23::ObservationOnly)
    );
    assert!(
        !serde_json::to_string(&collected.diagnostic)
            .unwrap()
            .contains("private-body")
    );
}

#[test]
fn actual_input_rejection_and_conversion_error_keep_their_actual_failure() {
    let rejected = crate::transform_request_data(
        &crate::test_transform_context(),
        json!({"model":"m","messages":[{"role":"alien","content":"private"}]}),
        D::Openai,
        U::Gemini,
        false,
    )
    .unwrap_err();
    assert_eq!(
        rejected
            .summary
            .collector_v23(TransformSideV23::Request)
            .status(),
        TransformStatusV23::Rejected
    );
    let error = crate::transform_result_with_usage(
        &crate::test_transform_context(),
        json!({"choices":"bad"}),
        U::Openai,
        D::Anthropic,
    )
    .unwrap_err();
    assert_eq!(
        error
            .summary
            .collector_v23(TransformSideV23::Response)
            .status(),
        TransformStatusV23::Error
    );
}

#[test]
fn direct_capture_and_absorption_exceed_legacy_caps_without_replaying_retained_facts() {
    let mut first = TransformDiagnosticCollector::default();
    let mut second = TransformDiagnosticCollector::default();
    for tokens in 1..=256 {
        for collector in [&mut first, &mut second] {
            collector.record_with_parameters(
                TransformDiagnosticFact {
                    sequence: 0,
                    phase: TransformPhase::RequestEncode,
                    semantic_unit: TransformSemanticUnit::RequestEnvelope,
                    outcome: TransformOutcomeKind::Lossless,
                    action: TransformAction::Synthesize,
                    reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
                    safe_summary: None,
                },
                TransformSafeParametersV23 {
                    default_max_tokens: Some(tokens),
                    ..Default::default()
                },
            );
        }
    }
    first.record_run_fact_v23(
        TransformSideV23::Request,
        TransformRunFactV23::ConversionCompleted,
    );
    let merged = merge_transform_summaries([first.into_summary(), second.into_summary()]);
    assert_eq!(merged.facts.len(), 32);
    assert_eq!(merged.total_fact_count, 512);
    let captured = merged
        .collector_v23(TransformSideV23::Request)
        .clone()
        .finish();
    assert_eq!(captured.status, TransformStatusV23::Converted);
    assert_eq!(captured.diagnostic.events.len(), 256);
    for (i, event) in captured.diagnostic.events.iter().enumerate() {
        assert_eq!(event.occurrence_count.get(), 2);
        assert_eq!(event.parameters.default_max_tokens, Some(i as u32 + 1));
    }
}

#[test]
fn run_facts_survive_zero_legacy_facts_and_do_not_imply_other_side_execution() {
    let mut completed = crate::TransformOutcomeSummary::default();
    completed.record_run_fact_v23(
        TransformSideV23::Request,
        TransformRunFactV23::PassthroughCompleted,
    );
    let merged = merge_transform_summaries([Default::default(), completed, Default::default()]);
    assert_eq!(merged.total_fact_count, 0);
    assert_eq!(
        merged.collector_v23(TransformSideV23::Request).status(),
        TransformStatusV23::Passthrough
    );
    assert!(
        !merged
            .collector_v23(TransformSideV23::Response)
            .has_run_fact()
    );
}

#[test]
fn stream_requires_actual_completion_and_keeps_observation_degradation_separate() {
    for downstream in [D::Openai, D::Anthropic, D::Gemini, D::Responses] {
        let mut transformer =
            crate::StreamTransformer::new(&crate::test_transform_context(), U::Openai, downstream);
        transformer.transform_event(crate::SseEvent{data:json!({"id":"chat-1","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"hello"},"finish_reason":null}]}).to_string(),..Default::default()}).unwrap();
        assert_eq!(
            transformer
                .diagnostics_snapshot()
                .collector_v23(TransformSideV23::Response)
                .status(),
            TransformStatusV23::Unknown
        );
        transformer.transform_event(crate::SseEvent{data:json!({"id":"chat-1","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}).to_string(),..Default::default()}).unwrap();
        transformer
            .transform_event(crate::SseEvent {
                data: "[DONE]".into(),
                ..Default::default()
            })
            .unwrap();
        transformer.validate_source_termination().unwrap();
        transformer.finalize_source_eof_events().unwrap();
        transformer.complete_v23();
        let expected = if downstream == D::Openai {
            TransformStatusV23::Passthrough
        } else {
            TransformStatusV23::Converted
        };
        assert_eq!(
            transformer
                .diagnostics_snapshot()
                .collector_v23(TransformSideV23::Response)
                .status(),
            expected,
            "{downstream:?}"
        );
    }
}

#[test]
fn actual_stream_loss_survives_interruption_but_raw_same_wire_observation_is_not_loss() {
    let frame = crate::SseEvent {
        data: json!({"responseId":"gemini-stream-1","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"thinking","thought":true,"thoughtSignature":"private-signature"},{"text":"answer"}]}}]}).to_string(),
        ..Default::default()
    };
    let mut cross =
        crate::StreamTransformer::new(&crate::test_transform_context(), U::Gemini, D::Openai);
    cross.transform_event(frame.clone()).unwrap();
    let mut interrupted = cross.diagnostics_snapshot();
    interrupted.record_run_fact_v23(TransformSideV23::Response, TransformRunFactV23::Interrupted);
    let captured = interrupted
        .collector_v23(TransformSideV23::Response)
        .clone()
        .finish();
    assert_eq!(captured.status, TransformStatusV23::Lossy);
    assert!(captured.diagnostic.events.iter().any(|e| e.reason_code
        == TransformReasonCode::ThoughtSignatureNotPortable
        && e.impact == TransformEventImpactV23::SemanticLoss));
    assert!(
        !serde_json::to_string(&captured.diagnostic)
            .unwrap()
            .contains("private-signature")
    );
    let mut native =
        crate::StreamTransformer::new(&crate::test_transform_context(), U::Gemini, D::Gemini);
    let output = native.transform_event(frame.clone()).unwrap();
    assert_eq!(output.value.events, vec![frame]);
    assert_eq!(
        native
            .diagnostics_snapshot()
            .collector_v23(TransformSideV23::Response)
            .status(),
        TransformStatusV23::Unknown
    );
    native
        .transform_event(crate::SseEvent {
            data: json!({"candidates":[{"index":0,"finishReason":"STOP"}]}).to_string(),
            ..Default::default()
        })
        .unwrap();
    native.validate_source_termination().unwrap();
    native.finalize_source_eof_events().unwrap();
    native.complete_v23();
    let captured = native
        .diagnostics_snapshot()
        .collector_v23(TransformSideV23::Response)
        .clone()
        .finish();
    assert_eq!(captured.status, TransformStatusV23::Passthrough);
    assert!(
        captured
            .diagnostic
            .events
            .iter()
            .all(|e| e.impact != TransformEventImpactV23::SemanticLoss)
    );
}

#[test]
fn actual_upstream_application_failure_is_independent_of_conversion_error() {
    let failed = json!({"id":"resp-failed","object":"response","created_at":1,"status":"failed","model":"m","output":[],"error":{"code":"server_error","message":"private-upstream-error"},"store":false});
    let passthrough = crate::transform_result_with_usage(
        &crate::test_transform_context(),
        failed.clone(),
        U::Responses,
        D::Responses,
    )
    .unwrap();
    assert_eq!(passthrough.value.value, failed);
    assert_eq!(
        passthrough.value.application_outcome,
        crate::ResponseApplicationOutcome::Failed
    );
    assert_eq!(
        passthrough
            .summary
            .collector_v23(TransformSideV23::Response)
            .status(),
        TransformStatusV23::Passthrough
    );
    let failure = crate::transform_result_with_usage(
        &crate::test_transform_context(),
        failed,
        U::Responses,
        D::Openai,
    )
    .unwrap_err();
    assert_eq!(
        failure.reason_code,
        TransformReasonCode::UpstreamApplicationFailed
    );
    let captured = failure
        .summary
        .collector_v23(TransformSideV23::Response)
        .clone()
        .finish();
    assert_eq!(captured.status, TransformStatusV23::Unknown);
    assert!(captured.diagnostic.events.is_empty());
}

#[test]
fn stream_usage_overflow_reaches_direct_capture_as_observation_only() {
    use crate::transform::stream::{session::SessionContext, usage::UsageMergeStrategy};
    use crate::transform::unified::UnifiedUsage;
    let mut session = SessionContext::default();
    let (_, summary) = super::super::capture_transform_diagnostics(|| {
        session.merge_usage(
            UnifiedUsage {
                input_tokens: u32::MAX,
                total_tokens: u32::MAX,
                ..Default::default()
            },
            UsageMergeStrategy::AnthropicFields,
        );
        session.merge_usage(
            UnifiedUsage {
                output_tokens: 1,
                ..Default::default()
            },
            UsageMergeStrategy::AnthropicFields,
        );
    });
    assert_eq!(summary.total_fact_count, 1);
    let captured = summary
        .collector_v23(TransformSideV23::Response)
        .clone()
        .finish();
    assert_eq!(captured.status, TransformStatusV23::Unknown);
    assert_eq!(
        captured.diagnostic.unavailable_reason,
        Some(DiagnosticUnavailableReasonV23::ObservationFailed)
    );
    assert_eq!(captured.diagnostic.events.len(), 1);
    assert_eq!(
        captured.diagnostic.events[0].reason_code,
        TransformReasonCode::UsageOverflow
    );
    assert_eq!(
        captured.diagnostic.events[0].impact,
        TransformEventImpactV23::ObservationOnly
    );
}
