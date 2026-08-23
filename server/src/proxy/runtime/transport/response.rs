use axum::{
    body::Bytes,
    http::{
        HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE,
        response::Builder as HttpResponseBuilder,
    },
    response::Response,
};
use serde_json::Value;

use crate::{
    schema::enum_def::{DownstreamProtocol, UpstreamProtocol},
    service::{
        transform::diagnostics::transform_failure,
        transform::{
            TransformAction, TransformDiagnosticCollector, TransformDiagnosticFact,
            TransformFailure, TransformFailureOrigin, TransformOutcomeKind,
            TransformOutcomeSummary, TransformPhase, TransformReasonCode, TransformSafeSummary,
            TransformSemanticUnit, transform_result_with_usage,
        },
        upstream_response::normalize_content_type,
    },
};

pub(super) fn response_content_type(headers: &HeaderMap) -> Option<String> {
    normalize_content_type(headers).map(|content_type| content_type.value)
}

pub(super) fn build_response_builder(
    status_code: StatusCode,
    response_headers: &HeaderMap,
) -> HttpResponseBuilder {
    let mut response_builder = Response::builder().status(status_code);
    for (name, value) in build_response_headers(response_headers) {
        if let Some(name) = name {
            response_builder = response_builder.header(name, value);
        }
    }
    response_builder
}

pub(super) fn build_response_headers(response_headers: &HeaderMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(content_type) = response_content_type(response_headers) {
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&content_type)
                .expect("normalized content type must be a valid header value"),
        );
    }
    headers
}

pub(crate) fn process_success_response_body(
    decompressed_body: &Bytes,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
) -> Result<
    (
        Bytes,
        crate::service::transform::ResponseApplicationOutcome,
        TransformOutcomeSummary,
    ),
    TransformFailure,
> {
    match serde_json::from_slice::<Value>(decompressed_body) {
        Ok(original_value) => {
            let output = transform_result_with_usage(
                original_value,
                upstream_protocol,
                downstream_protocol,
            )?;

            let body_bytes = if matches!(
                (upstream_protocol, downstream_protocol),
                (UpstreamProtocol::Openai, DownstreamProtocol::Openai)
                    | (UpstreamProtocol::Responses, DownstreamProtocol::Responses)
                    | (UpstreamProtocol::Anthropic, DownstreamProtocol::Anthropic)
                    | (UpstreamProtocol::Gemini, DownstreamProtocol::Gemini)
            ) {
                decompressed_body.clone()
            } else {
                Bytes::from(
                    serde_json::to_vec(&output.value.value)
                        .expect("serde_json::Value serialization is structurally infallible"),
                )
            };
            Ok((body_bytes, output.value.application_outcome, output.summary))
        }
        Err(_)
            if crate::service::transform::protocols_share_wire_format(
                downstream_protocol,
                upstream_protocol,
            ) =>
        {
            let mut collector = TransformDiagnosticCollector::default();
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseObserve,
                semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                outcome: TransformOutcomeKind::ObservationDegraded,
                action: TransformAction::PassThrough,
                reason_code: TransformReasonCode::ObservationParseFailed,
                safe_summary: Some(TransformSafeSummary::from_bytes(decompressed_body)),
            });
            Ok((
                decompressed_body.clone(),
                if upstream_protocol == UpstreamProtocol::Gemini {
                    crate::service::transform::ResponseApplicationOutcome::Indeterminate
                } else {
                    crate::service::transform::ResponseApplicationOutcome::Success
                },
                collector.into_summary(),
            ))
        }
        Err(_) => Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::SourceDecodeFailed,
            Some(TransformSafeSummary::from_bytes(decompressed_body)),
        )),
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{
            HeaderValue,
            header::{
                CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, LOCATION,
                RETRY_AFTER, SET_COOKIE, TRANSFER_ENCODING, WWW_AUTHENTICATE,
            },
        },
    };

    use super::*;

    fn responses_body(
        status: &str,
        incomplete_reason: Option<&str>,
        usage: Option<Value>,
    ) -> Bytes {
        let mut body = serde_json::json!({
            "id": "resp_terminal",
            "object": "response",
            "created_at": 1,
            "status": status,
            "model": "responses-model",
            "output": [{
                "type": "message",
                "id": "msg_terminal",
                "status": if status == "completed" { "completed" } else { "incomplete" },
                "role": "assistant",
                "content": [{
                    "type": "output_text",
                    "text": "partial or complete",
                    "annotations": [],
                    "logprobs": []
                }]
            }],
            "error": if status == "failed" {
                serde_json::json!({"code": "application_failed", "message": "private upstream detail"})
            } else {
                Value::Null
            },
            "store": false,
            "background": false
        });
        if let Some(reason) = incomplete_reason {
            body["incomplete_details"] = serde_json::json!({"reason": reason});
        }
        if let Some(usage) = usage {
            body["usage"] = usage;
        }
        Bytes::from(serde_json::to_vec_pretty(&body).expect("fixture serializes"))
    }

    fn anthropic_body(stop_reason: Value, content: Value) -> Bytes {
        Bytes::from(
            serde_json::to_vec_pretty(&serde_json::json!({
                "id": "msg_terminal",
                "type": "message",
                "role": "assistant",
                "content": content,
                "model": "anthropic-model",
                "stop_reason": stop_reason,
                "stop_sequence": null,
                "usage": {"input_tokens": 11, "output_tokens": 7}
            }))
            .expect("Anthropic fixture serializes"),
        )
    }

    fn gemini_candidate_body(finish_reason: &str, content: Option<Value>) -> Bytes {
        let mut candidate = serde_json::json!({
            "index": 0,
            "finishReason": finish_reason
        });
        if let Some(content) = content {
            candidate["content"] = content;
        }
        Bytes::from(
            serde_json::to_vec_pretty(&serde_json::json!({
                "responseId": "gemini-terminal",
                "candidates": [candidate]
            }))
            .expect("Gemini fixture serializes"),
        )
    }

    #[test]
    fn materialized_openai_response_counts_images_and_text_only_zero_exactly() {
        let response = |content: Value| {
            serde_json::json!({
                "id": "chatcmpl-images",
                "object": "chat.completion",
                "created": 1,
                "model": "model",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": content},
                    "finish_reason": "stop"
                }],
                "usage": {"malformed": "independent from content observation"}
            })
        };

        assert_eq!(
            crate::service::transform::response::materialized_response_output_image_count(
                &response(serde_json::json!("text only")),
                UpstreamProtocol::Openai,
            ),
            Some(0),
        );
        assert_eq!(
            crate::service::transform::response::materialized_response_output_image_count(
                &response(serde_json::json!([
                    {"type": "text", "text": "two images"},
                    {"type": "image_url", "image_url": {"url": "https://example.com/a.png"}},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,Yg=="}}
                ])),
                UpstreamProtocol::Openai,
            ),
            Some(2),
        );

        let responses = serde_json::json!({
            "id": "resp-images",
            "object": "response",
            "created_at": 1,
            "status": "completed",
            "model": "model",
            "output": [
                {"type": "message", "content": [{"type": "output_text", "text": "one image"}]},
                {"type": "image_generation_call", "id": "ig_1", "status": "completed", "result": "aW1hZ2U="}
            ]
        });
        assert_eq!(
            crate::service::transform::response::materialized_response_output_image_count(
                &responses,
                UpstreamProtocol::Responses,
            ),
            Some(1),
        );
    }

    #[test]
    fn downstream_success_builder_inherits_only_normalized_content_type() {
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("Application/JSON; Charset=UTF-8; profile=private"),
        );
        for (name, value) in [
            (CONTENT_LENGTH, "123"),
            (CONTENT_ENCODING, "gzip"),
            (TRANSFER_ENCODING, "chunked"),
            (SET_COOKIE, "session=secret"),
            (RETRY_AFTER, "60"),
            (LOCATION, "https://private.example/redirect"),
            (CACHE_CONTROL, "public"),
            (WWW_AUTHENTICATE, "Bearer private"),
        ] {
            headers.insert(name, HeaderValue::from_str(value).unwrap());
        }
        headers.insert(
            "x-provider-request-id",
            HeaderValue::from_static("private-id"),
        );

        let response = build_response_builder(StatusCode::OK, &headers)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            response.headers().get(CONTENT_TYPE).unwrap(),
            "application/json; charset=utf-8"
        );
        assert_eq!(response.headers().len(), 1);
    }

    #[test]
    fn invalid_duplicate_or_oversized_content_type_is_not_inherited() {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("invalid media type"));
        let response = build_response_builder(StatusCode::OK, &headers)
            .body(Body::empty())
            .unwrap();
        assert!(response.headers().is_empty());

        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.append(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        let response = build_response_builder(StatusCode::OK, &headers)
            .body(Body::empty())
            .unwrap();
        assert!(response.headers().is_empty());

        headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&format!("text/plain; private={}", "x".repeat(257))).unwrap(),
        );
        let response = build_response_builder(StatusCode::OK, &headers)
            .body(Body::empty())
            .unwrap();
        assert!(response.headers().is_empty());
    }

    #[test]
    fn same_wire_observation_preserves_exact_bytes() {
        let body = Bytes::from_static(
            br#"{
  "id":"chatcmpl-observe","object":"chat.completion","created":1,"model":"m",
  "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
  "usage":{"prompt_tokens":3,"completion_tokens":5,"total_tokens":8}
}"#,
        );

        let (output, outcome, summary) = process_success_response_body(
            &body,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Openai,
        )
        .expect("same-wire observation must not affect success");

        assert_eq!(output, body);
        assert_eq!(
            outcome,
            crate::service::transform::ResponseApplicationOutcome::Success
        );
        assert!(
            summary
                .outcome_counts
                .contains_key(&TransformOutcomeKind::Passthrough)
        );
    }

    #[test]
    fn same_wire_observation_failures_preserve_valid_and_invalid_json_bytes() {
        for body in [
            Bytes::from_static(br#"{"choices":"not-an-array"}"#),
            Bytes::from_static(b"{not-json}"),
        ] {
            let (output, outcome, summary) = process_success_response_body(
                &body,
                DownstreamProtocol::Openai,
                UpstreamProtocol::Openai,
            )
            .expect("same-wire observation failure must be non-fatal");

            assert_eq!(output, body);
            assert_eq!(
                outcome,
                crate::service::transform::ResponseApplicationOutcome::Success
            );
            assert!(summary.facts.iter().any(|fact| {
                fact.outcome == TransformOutcomeKind::ObservationDegraded
                    && fact.action == TransformAction::PassThrough
                    && fact.reason_code == TransformReasonCode::ObservationParseFailed
            }));
        }
    }

    #[test]
    fn cross_wire_invalid_upstream_body_is_a_typed_failure_without_passthrough() {
        for body in [
            Bytes::from_static(br#"{"choices":"not-an-array"}"#),
            Bytes::from_static(b"upstream-secret-not-json"),
        ] {
            let failure = process_success_response_body(
                &body,
                DownstreamProtocol::Responses,
                UpstreamProtocol::Openai,
            )
            .expect_err("cross-wire malformed response must fail");

            assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
            assert_eq!(failure.phase, TransformPhase::ResponseDecode);
            assert_eq!(failure.reason_code, TransformReasonCode::SourceDecodeFailed);
            assert!(failure.summary.facts[0].safe_summary.is_some());
        }
    }

    #[test]
    fn responses_same_wire_observes_terminal_and_usage_without_rewriting_bytes() {
        let usage = serde_json::json!({
            "input_tokens": 11,
            "output_tokens": 7,
            "total_tokens": 999,
            "input_tokens_details": {"cached_tokens": 3},
            "output_tokens_details": {"reasoning_tokens": 2}
        });

        for (status, reason, expected_outcome) in [
            (
                "completed",
                None,
                crate::service::transform::ResponseApplicationOutcome::Success,
            ),
            (
                "incomplete",
                Some("private_same_wire_reason"),
                crate::service::transform::ResponseApplicationOutcome::Success,
            ),
            (
                "failed",
                None,
                crate::service::transform::ResponseApplicationOutcome::Failed,
            ),
        ] {
            let body = responses_body(status, reason, Some(usage.clone()));
            let (output, outcome, _) = process_success_response_body(
                &body,
                DownstreamProtocol::Responses,
                UpstreamProtocol::Responses,
            )
            .expect("known same-wire terminal should be observed");

            assert_eq!(output, body, "{status}");
            assert_eq!(outcome, expected_outcome, "{status}");
        }
    }

    #[test]
    fn responses_same_wire_unknown_output_degrades_observation_without_masking_core_facts() {
        for (status, expected_outcome) in [
            (
                "completed",
                crate::service::transform::ResponseApplicationOutcome::Success,
            ),
            (
                "failed",
                crate::service::transform::ResponseApplicationOutcome::Failed,
            ),
        ] {
            let body = Bytes::from(format!(
                r#"{{
  "id":"resp_extension","object":"response","status":"{status}","model":"responses-model",
  "output":[{{"type":"vendor_future_item","private":{{"opaque":true}}}}],
  "error":{},
  "usage":{{"input_tokens":11,"output_tokens":7,"total_tokens":18}},
  "vendor_extension":{{"spacing":"must remain exact"}}
}}"#,
                if status == "failed" {
                    r#"{"code":"application_failed","message":"private upstream detail"}"#
                } else {
                    "null"
                }
            ));

            let (output, outcome, summary) = process_success_response_body(
                &body,
                DownstreamProtocol::Responses,
                UpstreamProtocol::Responses,
            )
            .expect("unknown same-wire output item must only degrade observation");

            assert_eq!(output, body, "{status}");
            assert_eq!(outcome, expected_outcome, "{status}");
            assert!(summary.facts.iter().any(|fact| {
                fact.outcome == TransformOutcomeKind::ObservationDegraded
                    && fact.action == TransformAction::PassThrough
                    && fact.reason_code == TransformReasonCode::ObservationParseFailed
            }));
            assert!(summary.facts.iter().all(|fact| {
                fact.safe_summary
                    .as_ref()
                    .is_none_or(|summary| summary.bytes > 0 && summary.event_count == 0)
            }));
        }
    }

    #[test]
    fn responses_cross_wire_maps_closed_incomplete_reasons_for_each_target() {
        for (source_reason, openai_reason, anthropic_reason, gemini_reason) in [
            ("max_tokens", "length", "max_tokens", "MAX_TOKENS"),
            ("max_output_tokens", "length", "max_tokens", "MAX_TOKENS"),
            ("content_filter", "content_filter", "refusal", "SAFETY"),
        ] {
            let body = responses_body("incomplete", Some(source_reason), None);
            for (protocol, pointer, expected) in [
                (
                    DownstreamProtocol::Openai,
                    "/choices/0/finish_reason",
                    openai_reason,
                ),
                (
                    DownstreamProtocol::Anthropic,
                    "/stop_reason",
                    anthropic_reason,
                ),
                (
                    DownstreamProtocol::Gemini,
                    "/candidates/0/finishReason",
                    gemini_reason,
                ),
            ] {
                let (output, outcome, _) =
                    process_success_response_body(&body, protocol, UpstreamProtocol::Responses)
                        .expect("known incomplete reason should transform");
                assert_eq!(
                    outcome,
                    crate::service::transform::ResponseApplicationOutcome::Success
                );
                let output: Value = serde_json::from_slice(&output).expect("target JSON");
                assert_eq!(
                    output.pointer(pointer).and_then(Value::as_str),
                    Some(expected),
                    "{source_reason} -> {protocol:?}"
                );
            }
        }
    }

    #[test]
    fn responses_cross_wire_unknown_or_failed_and_illegal_finals_fail_closed() {
        let unknown = responses_body("incomplete", Some("vendor_private_reason"), None);
        let failure = process_success_response_body(
            &unknown,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Responses,
        )
        .expect_err("unknown cross-wire reason must fail closed");
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnknownIncompleteReason
        );

        let failed = responses_body("failed", None, None);
        let failure = process_success_response_body(
            &failed,
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Responses,
        )
        .expect_err("failed cross-wire terminal must become a pre-commit failure");
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UpstreamApplicationFailed
        );

        for status in ["queued", "in_progress", "cancelled"] {
            let body = responses_body(status, None, None);
            let failure = process_success_response_body(
                &body,
                DownstreamProtocol::Responses,
                UpstreamProtocol::Responses,
            )
            .expect_err("non-terminal final body must fail closed");
            assert_eq!(
                failure.reason_code,
                TransformReasonCode::IllegalUpstreamTerminal,
                "{status}"
            );
        }
    }

    #[test]
    fn anthropic_cross_wire_maps_every_closed_non_stream_terminal() {
        for (source_reason, openai_reason, responses_status, responses_reason, gemini_reason) in [
            ("end_turn", "stop", "completed", None, "STOP"),
            ("stop_sequence", "stop", "completed", None, "STOP"),
            ("tool_use", "tool_calls", "completed", None, "STOP"),
            (
                "max_tokens",
                "length",
                "incomplete",
                Some("max_output_tokens"),
                "MAX_TOKENS",
            ),
            (
                "model_context_window_exceeded",
                "length",
                "incomplete",
                Some("max_output_tokens"),
                "MAX_TOKENS",
            ),
            (
                "refusal",
                "content_filter",
                "incomplete",
                Some("content_filter"),
                "SAFETY",
            ),
        ] {
            let content = if source_reason == "tool_use" {
                serde_json::json!([{
                    "type": "tool_use",
                    "id": "call_1",
                    "name": "lookup",
                    "input": {"q": "safe"}
                }])
            } else {
                serde_json::json!([{"type": "text", "text": "partial or complete"}])
            };
            let body = anthropic_body(serde_json::json!(source_reason), content);

            for (protocol, pointer, expected) in [
                (
                    DownstreamProtocol::Openai,
                    "/choices/0/finish_reason",
                    openai_reason,
                ),
                (DownstreamProtocol::Responses, "/status", responses_status),
                (
                    DownstreamProtocol::Gemini,
                    "/candidates/0/finishReason",
                    gemini_reason,
                ),
            ] {
                let (output, outcome, _) =
                    process_success_response_body(&body, protocol, UpstreamProtocol::Anthropic)
                        .expect("known Anthropic terminal should transform");
                assert_eq!(
                    outcome,
                    crate::service::transform::ResponseApplicationOutcome::Success
                );
                let output: Value = serde_json::from_slice(&output).expect("target JSON");
                assert_eq!(
                    output.pointer(pointer).and_then(Value::as_str),
                    Some(expected),
                    "{source_reason} -> {protocol:?}"
                );
                if protocol == DownstreamProtocol::Responses {
                    assert_eq!(
                        output
                            .pointer("/incomplete_details/reason")
                            .and_then(Value::as_str),
                        responses_reason,
                        "{source_reason} -> Responses incomplete reason"
                    );
                }
            }
        }
    }

    #[test]
    fn anthropic_same_wire_preserves_known_and_degraded_terminal_bytes() {
        let cases = [
            (
                "known",
                anthropic_body(
                    serde_json::json!("end_turn"),
                    serde_json::json!([{"type":"text","text":"ok"}]),
                ),
                false,
            ),
            (
                "pause",
                anthropic_body(
                    serde_json::json!("pause_turn"),
                    serde_json::json!([{"type":"text","text":"paused"}]),
                ),
                true,
            ),
            (
                "unknown-stop",
                anthropic_body(
                    serde_json::json!("private_future_stop"),
                    serde_json::json!([{"type":"text","text":"future"}]),
                ),
                true,
            ),
            (
                "null-stop",
                anthropic_body(
                    Value::Null,
                    serde_json::json!([{"type":"text","text":"partial"}]),
                ),
                true,
            ),
            (
                "unknown-block",
                anthropic_body(
                    serde_json::json!("end_turn"),
                    serde_json::json!([{"type":"vendor_future_block","private":true}]),
                ),
                true,
            ),
            ("bad-json", Bytes::from_static(b"{private-not-json}"), true),
        ];

        for (case, body, degraded) in cases {
            let (output, outcome, summary) = process_success_response_body(
                &body,
                DownstreamProtocol::Anthropic,
                UpstreamProtocol::Anthropic,
            )
            .expect("same-wire Anthropic body must remain pass-through");

            assert_eq!(output, body, "{case}: exact bytes");
            assert_eq!(
                outcome,
                crate::service::transform::ResponseApplicationOutcome::Success,
                "{case}"
            );
            assert_eq!(
                summary.facts.iter().any(|fact| {
                    fact.outcome == TransformOutcomeKind::ObservationDegraded
                        && fact.action == TransformAction::PassThrough
                        && fact.reason_code == TransformReasonCode::ObservationParseFailed
                }),
                degraded,
                "{case}: observation degradation"
            );
        }
    }

    #[test]
    fn anthropic_cross_wire_rejects_pause_unknown_null_unknown_block_and_bad_json() {
        let cases = [
            (
                "pause",
                anthropic_body(
                    serde_json::json!("pause_turn"),
                    serde_json::json!([{"type":"text","text":"private"}]),
                ),
                TransformReasonCode::IllegalUpstreamTerminal,
            ),
            (
                "unknown-stop",
                anthropic_body(
                    serde_json::json!("private_future_stop"),
                    serde_json::json!([{"type":"text","text":"private"}]),
                ),
                TransformReasonCode::UnknownStopReason,
            ),
            (
                "null-stop",
                anthropic_body(
                    Value::Null,
                    serde_json::json!([{"type":"text","text":"private"}]),
                ),
                TransformReasonCode::IllegalUpstreamTerminal,
            ),
            (
                "unknown-block",
                anthropic_body(
                    serde_json::json!("end_turn"),
                    serde_json::json!([{"type":"vendor_future_block","private":true}]),
                ),
                TransformReasonCode::UnknownSemanticUnit,
            ),
            (
                "bad-json",
                Bytes::from_static(b"{private-not-json}"),
                TransformReasonCode::SourceDecodeFailed,
            ),
        ];

        for (case, body, expected_reason) in cases {
            let failure = process_success_response_body(
                &body,
                DownstreamProtocol::Openai,
                UpstreamProtocol::Anthropic,
            )
            .expect_err("cross-wire Anthropic terminal must fail closed");
            assert_eq!(
                failure.origin,
                TransformFailureOrigin::UpstreamPayload,
                "{case}"
            );
            assert_eq!(failure.reason_code, expected_reason, "{case}");
            assert!(failure.summary.facts.iter().all(|fact| {
                fact.safe_summary
                    .as_ref()
                    .is_none_or(|summary| summary.bytes > 0 && summary.event_count == 0)
            }));
        }
    }

    #[test]
    fn anthropic_usage_overflow_degrades_same_wire_and_fails_cross_wire() {
        let body = Bytes::from(
            serde_json::to_vec_pretty(&serde_json::json!({
                "id": "msg_usage_overflow",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "text", "text": "private"}],
                "model": "anthropic-model",
                "stop_reason": "end_turn",
                "stop_sequence": null,
                "usage": {
                    "input_tokens": u32::MAX,
                    "output_tokens": 1,
                    "cache_read_input_tokens": 1
                }
            }))
            .expect("overflow fixture serializes"),
        );

        let (output, outcome, summary) = process_success_response_body(
            &body,
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Anthropic,
        )
        .expect("same-wire usage overflow must not rewrite or reject provider bytes");
        assert_eq!(output, body);
        assert_eq!(
            outcome,
            crate::service::transform::ResponseApplicationOutcome::Success
        );
        assert!(summary.facts.iter().any(|fact| {
            fact.outcome == TransformOutcomeKind::ObservationDegraded
                && fact.action == TransformAction::PassThrough
        }));

        let (output, outcome, summary) = process_success_response_body(
            &body,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Anthropic,
        )
        .expect("cross-wire response should omit only unrepresentable usage");
        assert_eq!(
            outcome,
            crate::service::transform::ResponseApplicationOutcome::Success
        );
        let output: Value = serde_json::from_slice(&output).expect("OpenAI response JSON");
        assert!(output.get("usage").is_none());
        assert!(summary.facts.iter().any(|fact| {
            fact.semantic_unit == TransformSemanticUnit::Usage
                && fact.outcome == TransformOutcomeKind::ObservationDegraded
                && fact.action == TransformAction::Drop
                && fact.reason_code == TransformReasonCode::UsageOverflow
        }));
    }

    #[test]
    fn gemini_cross_wire_maps_stop_max_safety_and_prompt_block_terminals() {
        let text_content = serde_json::json!({
            "role":"model",
            "parts":[{"text":"partial or complete"}]
        });
        for (reason, openai, responses_status, responses_reason, anthropic) in [
            ("STOP", "stop", "completed", None, "end_turn"),
            (
                "MAX_TOKENS",
                "length",
                "incomplete",
                Some("max_output_tokens"),
                "max_tokens",
            ),
        ] {
            let body = gemini_candidate_body(reason, Some(text_content.clone()));
            for (target, pointer, expected) in [
                (
                    DownstreamProtocol::Openai,
                    "/choices/0/finish_reason",
                    openai,
                ),
                (DownstreamProtocol::Responses, "/status", responses_status),
                (DownstreamProtocol::Anthropic, "/stop_reason", anthropic),
            ] {
                let (output, outcome, _) =
                    process_success_response_body(&body, target, UpstreamProtocol::Gemini)
                        .expect("confirmed Gemini terminal should transform");
                assert_eq!(
                    outcome,
                    crate::service::transform::ResponseApplicationOutcome::Success
                );
                let output: Value = serde_json::from_slice(&output).expect("target JSON");
                assert_eq!(
                    output.pointer(pointer).and_then(Value::as_str),
                    Some(expected),
                    "{reason} -> {target:?}"
                );
                if target == DownstreamProtocol::Responses {
                    assert_eq!(
                        output
                            .pointer("/incomplete_details/reason")
                            .and_then(Value::as_str),
                        responses_reason,
                        "{reason} -> Responses"
                    );
                }
            }
        }

        for reason in [
            "SAFETY",
            "RECITATION",
            "LANGUAGE",
            "BLOCKLIST",
            "PROHIBITED_CONTENT",
            "SPII",
            "IMAGE_SAFETY",
            "IMAGE_PROHIBITED_CONTENT",
            "IMAGE_RECITATION",
            "ESCALATION",
            "MODEL_ARMOR",
        ] {
            let body = gemini_candidate_body(reason, None);
            for (target, pointer, expected) in [
                (
                    DownstreamProtocol::Openai,
                    "/choices/0/finish_reason",
                    "content_filter",
                ),
                (DownstreamProtocol::Responses, "/status", "incomplete"),
                (DownstreamProtocol::Anthropic, "/stop_reason", "refusal"),
            ] {
                let (output, outcome, _) =
                    process_success_response_body(&body, target, UpstreamProtocol::Gemini)
                        .expect("Gemini safety terminal should transform");
                assert_eq!(
                    outcome,
                    crate::service::transform::ResponseApplicationOutcome::Success
                );
                let output: Value = serde_json::from_slice(&output).expect("target JSON");
                assert_eq!(
                    output.pointer(pointer).and_then(Value::as_str),
                    Some(expected),
                    "{reason} -> {target:?}"
                );
                if target == DownstreamProtocol::Responses {
                    assert_eq!(
                        output
                            .pointer("/incomplete_details/reason")
                            .and_then(Value::as_str),
                        Some("content_filter")
                    );
                }
            }
        }

        for block_reason in ["SAFETY", "JAILBREAK", "OTHER"] {
            let body = Bytes::from(
                serde_json::to_vec_pretty(&serde_json::json!({
                    "promptFeedback":{"blockReason":block_reason},
                    "usageMetadata":{
                        "promptTokenCount":3,
                        "candidatesTokenCount":0,
                        "totalTokenCount":3
                    }
                }))
                .expect("prompt block fixture serializes"),
            );
            for (target, pointer, expected) in [
                (
                    DownstreamProtocol::Openai,
                    "/choices/0/finish_reason",
                    "content_filter",
                ),
                (DownstreamProtocol::Responses, "/status", "incomplete"),
                (DownstreamProtocol::Anthropic, "/stop_reason", "refusal"),
            ] {
                let (output, outcome, _) =
                    process_success_response_body(&body, target, UpstreamProtocol::Gemini)
                        .expect("Gemini prompt block should transform");
                assert_eq!(
                    outcome,
                    crate::service::transform::ResponseApplicationOutcome::Success
                );
                let output: Value = serde_json::from_slice(&output).expect("target JSON");
                assert_eq!(
                    output.pointer(pointer).and_then(Value::as_str),
                    Some(expected),
                    "{block_reason} -> {target:?}"
                );
            }
        }
    }

    #[test]
    fn gemini_stop_with_reasoning_and_tool_call_preserves_association() {
        let body = gemini_candidate_body(
            "STOP",
            Some(serde_json::json!({
                "role":"model",
                "parts":[
                    {"text":"thinking","thought":true,"thoughtSignature":"sig-safe"},
                    {"functionCall":{"name":"lookup","args":{"q":"safe"}},
                     "thoughtSignature":"sig-tool"}
                ]
            })),
        );
        let (output, outcome, _) = process_success_response_body(
            &body,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Gemini,
        )
        .expect("STOP tool call should transform");
        assert_eq!(
            outcome,
            crate::service::transform::ResponseApplicationOutcome::Success
        );
        let output: Value = serde_json::from_slice(&output).expect("OpenAI JSON");
        assert_eq!(
            output.pointer("/choices/0/finish_reason"),
            Some(&serde_json::json!("tool_calls"))
        );
        assert_eq!(
            output.pointer("/choices/0/message/reasoning_content"),
            Some(&serde_json::json!("thinking"))
        );
        assert_eq!(
            output.pointer("/choices/0/message/tool_calls/0/function/name"),
            Some(&serde_json::json!("lookup"))
        );
        assert!(
            output
                .pointer("/choices/0/message/tool_calls/0/id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.starts_with("gemini-call-"))
        );
    }

    #[test]
    fn gemini_same_wire_preserves_bytes_and_withholds_usage_for_unconfirmed_terminals() {
        let cases = [
            (
                "stop",
                gemini_candidate_body(
                    "STOP",
                    Some(serde_json::json!({"role":"model","parts":[{"text":"ok"}]})),
                ),
                crate::service::transform::ResponseApplicationOutcome::Success,
                false,
            ),
            (
                "application-failure",
                gemini_candidate_body("MALFORMED_FUNCTION_CALL", None),
                crate::service::transform::ResponseApplicationOutcome::Failed,
                true,
            ),
            (
                "unknown",
                gemini_candidate_body("FUTURE_REASON", None),
                crate::service::transform::ResponseApplicationOutcome::Indeterminate,
                true,
            ),
            (
                "unspecified",
                gemini_candidate_body("FINISH_REASON_UNSPECIFIED", None),
                crate::service::transform::ResponseApplicationOutcome::Indeterminate,
                true,
            ),
            (
                "missing",
                Bytes::from_static(br#"{"candidates":[{"index":0}]}"#),
                crate::service::transform::ResponseApplicationOutcome::Indeterminate,
                true,
            ),
            (
                "multi",
                Bytes::from_static(
                    br#"{"candidates":[{"index":0,"finishReason":"STOP"},{"index":1,"finishReason":"STOP"}]}"#,
                ),
                crate::service::transform::ResponseApplicationOutcome::Indeterminate,
                true,
            ),
            (
                "bad-index",
                Bytes::from_static(
                    br#"{"candidates":[{"index":9,"finishReason":"STOP"}]}"#,
                ),
                crate::service::transform::ResponseApplicationOutcome::Indeterminate,
                true,
            ),
            (
                "bad-json",
                Bytes::from_static(b"{private-not-json}"),
                crate::service::transform::ResponseApplicationOutcome::Indeterminate,
                true,
            ),
        ];

        for (case, body, expected_outcome, degraded) in cases {
            let (output, outcome, summary) = process_success_response_body(
                &body,
                DownstreamProtocol::Gemini,
                UpstreamProtocol::Gemini,
            )
            .expect("same-wire Gemini body should remain pass-through");
            assert_eq!(output, body, "{case}: exact bytes");
            assert_eq!(outcome, expected_outcome, "{case}: outcome");
            assert_eq!(
                summary.facts.iter().any(|fact| {
                    fact.outcome == TransformOutcomeKind::ObservationDegraded
                        && fact.action == TransformAction::PassThrough
                        && fact.reason_code == TransformReasonCode::ObservationParseFailed
                }),
                degraded,
                "{case}: observation degradation"
            );
        }
    }

    #[test]
    fn gemini_cross_wire_rejects_failed_unconfirmed_and_malformed_terminals() {
        let cases = [
            (
                "application-failure",
                gemini_candidate_body("MALFORMED_FUNCTION_CALL", None),
                TransformReasonCode::UpstreamApplicationFailed,
            ),
            (
                "unknown",
                gemini_candidate_body("FUTURE_REASON", None),
                TransformReasonCode::UnknownStopReason,
            ),
            (
                "unspecified",
                gemini_candidate_body("FINISH_REASON_UNSPECIFIED", None),
                TransformReasonCode::IllegalUpstreamTerminal,
            ),
            (
                "missing",
                Bytes::from_static(br#"{"candidates":[{"index":0}]}"#),
                TransformReasonCode::IllegalUpstreamTerminal,
            ),
            (
                "multi",
                Bytes::from_static(
                    br#"{"candidates":[{"index":0,"finishReason":"STOP"},{"index":1,"finishReason":"STOP"}]}"#,
                ),
                TransformReasonCode::UnsupportedContent,
            ),
            (
                "bad-index",
                Bytes::from_static(
                    br#"{"candidates":[{"index":7,"finishReason":"STOP"}]}"#,
                ),
                TransformReasonCode::UnsupportedContent,
            ),
            (
                "bad-json",
                Bytes::from_static(b"{private-not-json}"),
                TransformReasonCode::SourceDecodeFailed,
            ),
        ];

        for (case, body, expected_reason) in cases {
            for target in [
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
            ] {
                let failure =
                    process_success_response_body(&body, target, UpstreamProtocol::Gemini)
                        .expect_err("cross-wire Gemini terminal should fail before headers");
                assert_eq!(failure.reason_code, expected_reason, "{case} -> {target:?}");
                assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
            }
        }
    }

    #[test]
    fn gemini_nonstream_usage_uses_inclusive_formula_and_nonduplicated_meters() {
        let body = Bytes::from(
            serde_json::to_vec_pretty(&serde_json::json!({
                "responseId":"gemini-usage",
                "candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"text":"ok"}
                ]},"finishReason":"STOP"}],
                "usageMetadata":{
                    "promptTokenCount":11,
                    "candidatesTokenCount":7,
                    "cachedContentTokenCount":3,
                    "thoughtsTokenCount":2,
                    "toolUsePromptTokenCount":1,
                    "totalTokenCount":21,
                    "promptTokensDetails":[
                        {"modality":"TEXT","tokenCount":8},
                        {"modality":"IMAGE","tokenCount":3}
                    ],
                    "cacheTokensDetails":[{"modality":"IMAGE","tokenCount":3}],
                    "candidatesTokensDetails":[
                        {"modality":"TEXT","tokenCount":5},
                        {"modality":"IMAGE","tokenCount":2}
                    ],
                    "toolUsePromptTokensDetails":[
                        {"modality":"TEXT","tokenCount":1}
                    ]
                }
            }))
            .expect("Gemini usage fixture serializes"),
        );

        for target in [
            DownstreamProtocol::Gemini,
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
        ] {
            let (_, outcome, _) =
                process_success_response_body(&body, target, UpstreamProtocol::Gemini)
                    .expect("valid Gemini usage should transform");
            assert_eq!(
                outcome,
                crate::service::transform::ResponseApplicationOutcome::Success
            );
            let source: Value = serde_json::from_slice(&body).expect("source JSON");
            let usage = crate::service::transform::transform_result(
                source,
                UpstreamProtocol::Gemini,
                target,
            )
            .expect("valid Gemini usage should project")
            .value
            .1
            .expect("projection usage");
            assert_eq!(usage.input_tokens, 12, "{target:?}");
            assert_eq!(usage.output_tokens, 9, "{target:?}");
            assert_eq!(usage.total_tokens, 21, "{target:?}");
            assert_eq!(usage.input_image_tokens, Some(3), "{target:?}");
            assert_eq!(usage.output_image_tokens, Some(2), "{target:?}");
            assert_eq!(usage.cached_tokens, Some(3), "{target:?}");
            assert_eq!(usage.reasoning_tokens, Some(2), "{target:?}");
        }
    }

    #[test]
    fn gemini_total_mismatch_warns_without_failure_or_provider_rewrite() {
        let body = Bytes::from_static(
            br#"{"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"ok"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7,"thoughtsTokenCount":2,"toolUsePromptTokenCount":1,"totalTokenCount":999}}"#,
        );
        let (output, outcome, _) = process_success_response_body(
            &body,
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Gemini,
        )
        .expect("reported total mismatch should not fail");
        assert_eq!(output, body);
        assert_eq!(
            outcome,
            crate::service::transform::ResponseApplicationOutcome::Success
        );
    }

    #[test]
    fn gemini_invalid_usage_is_same_wire_degraded_and_cross_wire_failed() {
        for (case, usage, cross_wire_reason) in [
            (
                "negative",
                serde_json::json!({"promptTokenCount":-1,"candidatesTokenCount":7,
                    "totalTokenCount":6}),
                TransformReasonCode::SourceDecodeFailed,
            ),
            (
                "type",
                serde_json::json!({"promptTokenCount":"11","candidatesTokenCount":7,
                    "totalTokenCount":18}),
                TransformReasonCode::SourceDecodeFailed,
            ),
            (
                "overflow",
                serde_json::json!({"promptTokenCount":u32::MAX,
                    "toolUsePromptTokenCount":1,"candidatesTokenCount":0,
                    "totalTokenCount":u32::MAX}),
                TransformReasonCode::UsageOverflow,
            ),
            (
                "component-conflict",
                serde_json::json!({"promptTokenCount":3,"candidatesTokenCount":0,
                    "cachedContentTokenCount":4,"totalTokenCount":3}),
                TransformReasonCode::UsageComponentConflict,
            ),
        ] {
            let body = Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "candidates":[{"index":0,"content":{"role":"model","parts":[
                        {"text":"private usage response"}
                    ]},"finishReason":"STOP"}],
                    "usageMetadata":usage
                }))
                .expect("invalid usage fixture serializes"),
            );
            let (output, outcome, summary) = process_success_response_body(
                &body,
                DownstreamProtocol::Gemini,
                UpstreamProtocol::Gemini,
            )
            .expect("same-wire invalid usage must remain raw");
            assert_eq!(output, body, "{case}");
            assert_eq!(
                outcome,
                crate::service::transform::ResponseApplicationOutcome::Success,
                "{case}"
            );
            let projection_reason = match cross_wire_reason {
                TransformReasonCode::SourceDecodeFailed => {
                    TransformReasonCode::ObservationParseFailed
                }
                reason => reason,
            };
            assert!(
                summary.facts.iter().any(|fact| {
                    fact.outcome == TransformOutcomeKind::ObservationDegraded
                        && fact.action == TransformAction::PassThrough
                        && fact.reason_code == projection_reason
                }),
                "{case}: {summary:?}"
            );

            let (output, outcome, summary) = process_success_response_body(
                &body,
                DownstreamProtocol::Openai,
                UpstreamProtocol::Gemini,
            )
            .expect("cross-wire response should omit only invalid usage metadata");
            assert_eq!(
                outcome,
                crate::service::transform::ResponseApplicationOutcome::Success,
                "{case}"
            );
            let output: Value = serde_json::from_slice(&output).expect("OpenAI response JSON");
            assert!(output.get("usage").is_none(), "{case}");
            assert!(summary.facts.iter().any(|fact| {
                fact.semantic_unit == TransformSemanticUnit::Usage
                    && fact.outcome == TransformOutcomeKind::ObservationDegraded
                    && fact.action == TransformAction::Drop
                    && fact.reason_code == projection_reason
            }));
        }
    }
}
