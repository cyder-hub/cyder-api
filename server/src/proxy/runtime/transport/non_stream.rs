use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4, ArtifactKindV4,
    FailedArtifactManifestInputV4, RequestRecordId, TransformAction, TransformOutcomeKind,
    TransformPhase, TransformReasonCode, TransformSegmentV3, TransformSemanticUnit,
};
use std::sync::Arc;

use axum::http::header::CONTENT_TYPE;
use chrono::Utc;

use super::{
    ProxyRequestFailure, ProxyRequestOutcome, ProxyResponseMode,
    client::{capture_error_response_with_deadline, read_complete_response_with_cancellation},
    response::{
        build_response_headers, process_success_response_body_with_public_model_identity,
        response_content_type,
    },
};
use tokio::sync::Mutex as TokioMutex;
use {
    crate::config::{NonStreamResponseConfig, ProxyTimeoutConfig},
    crate::proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
        cancellation::ProxyCancellationContext,
        classify_transform_failure, classify_upstream_status_captured,
        logging::{
            RequestEvidenceContext, RequestEvidenceStatus, log_transform_failure,
            log_transform_summary,
        },
        response_materializer::{
            DownstreamArtifactApplicability, MaterializedHttpResponse, materialize_ready_response,
        },
        runtime::{
            api_key_lease::ApiKeyRequestLeaseFinalizer,
            log_writer::{apply_final_error_fact, finalize_non_streaming_evidence_context},
        },
        util::json_top_level_field_count_from_bytes,
        utility::{UtilityResponseKind, observe_gemini_count_tokens_response},
    },
    crate::service::{
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactPlaintextReservation,
            ArtifactStore,
        },
        request_evidence::RequestEvidenceHandle,
        upstream_response::{
            UpstreamResponseArtifactBody, normalize_content_type, parse_content_encoding,
        },
    },
    cyder_domain::enums::ReportedCostProfile,
    cyder_domain::usage::{UsageEvidenceSource, UsageMeter},
    cyder_transform::observe_non_stream_body,
    cyder_transform::{
        ResponseApplicationOutcome, TransformContext, TransformDiagnosticCollector,
        TransformDiagnosticFact, TransformFailure, TransformOutcomeSummary, TransformSafeSummary,
        materialized_response_output_image_count, observe_anthropic_response_usage_bytes,
        observe_gemini_usage_bytes, observe_openai_embedding_usage_bytes,
        observe_openai_rerank_usage_bytes, observe_openai_response_usage_bytes,
        observe_responses_usage_bytes, protocols_share_wire_format,
    },
};

fn upstream_response_content_type(headers: &reqwest::header::HeaderMap) -> ArtifactContentTypeV4 {
    let normalized = normalize_content_type(headers);
    ArtifactContentTypeV4::classify(
        normalized
            .as_ref()
            .map(|content_type| content_type.value.as_str()),
    )
}

fn ready_failed_upstream_response_capture(
    request_id: &str,
    content_type: ArtifactContentTypeV4,
    failure_code: ArtifactFailureCodeV4,
    original_size_bytes: Option<i64>,
) -> ArtifactCaptureHandle {
    ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV4 {
        request_id: RequestRecordId::parse(request_id)
            .expect("authenticated proxy request id must remain valid"),
        artifact_kind: ArtifactKindV4::UpstreamResponse,
        failure_code,
        content_type,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes,
        captured_at: Utc::now().timestamp_millis().max(0),
    })
    .expect("typed upstream response failure must form an Artifact manifest")
}

fn complete_upstream_response_capture(
    artifact_store: &dyn ArtifactStore,
    request_id: &str,
    content_type: ArtifactContentTypeV4,
    bytes: bytes::Bytes,
    plaintext_reservation: Option<ArtifactPlaintextReservation>,
) -> ArtifactCaptureHandle {
    let original_size_bytes = i64::try_from(bytes.len()).ok();
    let request = ArtifactCaptureRequestV4::try_new(
        request_id,
        ArtifactKindV4::UpstreamResponse,
        content_type,
        ArtifactContentEncodingV4::Identity,
        bytes,
        Utc::now().timestamp_millis().max(0),
    );
    let Ok(request) = request else {
        crate::error_event!(
            "artifact.upstream_response_capture_contract_invalid",
            failure_code = ArtifactFailureCodeV4::WriterUnavailable.as_str(),
        );
        return ready_failed_upstream_response_capture(
            request_id,
            content_type,
            ArtifactFailureCodeV4::WriterUnavailable,
            original_size_bytes,
        );
    };
    match plaintext_reservation {
        Some(reservation) => {
            artifact_store.capture_with_plaintext_reservation(request, reservation)
        }
        None => artifact_store.capture(request),
    }
}

fn record_upstream_response_capture(
    evidence: &RequestEvidenceHandle,
    capture: ArtifactCaptureHandle,
) {
    if !evidence.record_artifact_capture(ArtifactKindV4::UpstreamResponse, capture) {
        crate::warn_event!(
            "artifact.upstream_response_capture_not_recorded",
            artifact_kind = ArtifactKindV4::UpstreamResponse.as_str(),
            reason = "duplicate_or_terminal",
        );
    }
}

fn observe_wire_usage(
    evidence: &RequestEvidenceHandle,
    response_mode: ProxyResponseMode,
    body: &[u8],
    usage_required: bool,
) {
    let observation = match response_mode {
        ProxyResponseMode::Generation {
            upstream_protocol: cyder_domain::enums::UpstreamProtocol::Openai,
            ..
        } => observe_openai_response_usage_bytes(body, usage_required),
        ProxyResponseMode::Generation {
            upstream_protocol: cyder_domain::enums::UpstreamProtocol::Responses,
            ..
        } => observe_responses_usage_bytes(body, usage_required),
        ProxyResponseMode::Generation {
            upstream_protocol: cyder_domain::enums::UpstreamProtocol::Anthropic,
            ..
        } => observe_anthropic_response_usage_bytes(body, usage_required),
        ProxyResponseMode::Generation {
            upstream_protocol: cyder_domain::enums::UpstreamProtocol::Gemini,
            ..
        } => observe_gemini_usage_bytes(body, usage_required),
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::Embeddings,
            ..
        } => observe_openai_embedding_usage_bytes(body).map(Some),
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::Rerank,
            ..
        } => observe_openai_rerank_usage_bytes(body).map(Some),
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::GeminiCountTokens,
            ..
        } => Ok(None),
    };

    match observation {
        Ok(Some(observation)) => match evidence.apply_usage_observation(&observation) {
            Ok(true) => {}
            Ok(false) => crate::warn_event!(
                "usage.wire_observation_not_applied",
                reason = "missing_or_terminal_fact_draft",
            ),
            Err(error) => {
                crate::error_event!("usage.wire_observation_invalid", error = error.to_string(),)
            }
        },
        Ok(None) => {}
        Err(error) => {
            crate::error_event!("usage.wire_producer_failed", error = error.to_string(),)
        }
    }
}

fn observe_reported_cost(
    evidence: &RequestEvidenceHandle,
    profile: ReportedCostProfile,
    body: &[u8],
    observed_at: i64,
) {
    let observation = observe_non_stream_body(profile, body, observed_at.max(0));
    if !evidence.apply_reported_cost_observation(&observation) {
        crate::warn_event!(
            "cost.reported_observation_not_applied",
            reason = "profile_mismatch_duplicate_or_terminal",
        );
    }
}

fn observe_materialized_output_image_count(
    evidence: &RequestEvidenceHandle,
    output_image_count: Option<i64>,
) {
    let Some(output_image_count) = output_image_count else {
        return;
    };
    match evidence.observe_usage_meter(
        UsageMeter::ImageOutputCount,
        output_image_count,
        UsageEvidenceSource::DerivedExact,
    ) {
        Ok(true) => {}
        Ok(false) => crate::warn_event!(
            "usage.materialized_response_observation_not_applied",
            reason = "missing_or_terminal_fact_draft",
        ),
        Err(error) => crate::error_event!(
            "usage.materialized_response_observation_invalid",
            error = error.to_string(),
        ),
    }
}

fn observe_explicit_wire_outcome(
    evidence: &RequestEvidenceHandle,
    response_mode: ProxyResponseMode,
    body: &[u8],
) {
    let ProxyResponseMode::Generation {
        upstream_protocol: cyder_domain::enums::UpstreamProtocol::Responses,
        ..
    } = response_mode
    else {
        return;
    };
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(body) else {
        return;
    };
    let status = body
        .get("status")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            body.get("response")
                .and_then(|response| response.get("status"))
                .and_then(serde_json::Value::as_str)
        });
    let outcome = match status {
        Some("completed" | "incomplete") => Some(cyder_domain::enums::UpstreamOutcome::Succeeded),
        Some("failed" | "cancelled") => Some(cyder_domain::enums::UpstreamOutcome::Failed),
        _ if matches!(
            body.get("type").and_then(serde_json::Value::as_str),
            Some("error" | "response.error")
        ) =>
        {
            Some(cyder_domain::enums::UpstreamOutcome::Failed)
        }
        _ => None,
    };
    if let Some(outcome) = outcome {
        evidence.record_upstream_outcome(outcome);
    }
}

fn record_non_stream_response_transform_diagnostics(
    context: &RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
    failure: Option<&TransformFailure>,
) -> bool {
    match context.evidence.record_transform_diagnostics(
        TransformSegmentV3::NonStreamResponse,
        protocols_share_wire_format(context.downstream_protocol, context.upstream_protocol),
        summary,
        failure,
    ) {
        Ok(true) => true,
        Ok(false) => {
            crate::warn_event!(
                "persistence.non_stream_response_transform_diagnostic_not_recorded",
                segment = "NON_STREAM_RESPONSE",
                reason = "duplicate_or_terminal",
            );
            false
        }
        Err(error) => {
            crate::error_event!(
                "persistence.non_stream_response_transform_diagnostic_invalid",
                segment = "NON_STREAM_RESPONSE",
                error = error.to_string(),
            );
            false
        }
    }
}

pub(super) async fn handle_non_streaming_response(
    transform_context: &TransformContext,
    cancellation: &ProxyCancellationContext,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    artifact_store: &dyn ArtifactStore,
    model_str: String,
    public_model_identity: Option<&str>,
    response: reqwest::Response,
    url: &str,
    mut api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    response_mode: ProxyResponseMode,
    reported_cost_profile: ReportedCostProfile,
    upstream_error_body_limit_bytes: usize,
    non_stream_response_limits: &NonStreamResponseConfig,
    response_visibility: ResponseVisibilityTracker,
    proxy_timeouts: &ProxyTimeoutConfig,
) -> Result<ProxyRequestOutcome, ProxyRequestFailure> {
    let status_code = response.status();
    let response_headers = response.headers().clone();
    let artifact_content_type = upstream_response_content_type(&response_headers);
    let (request_id, log_id) = {
        let context = evidence_context.lock().await;
        (context.request_id.clone(), context.id)
    };
    let content_encoding = parse_content_encoding(&response_headers)
        .map(|encoding| encoding.as_str())
        .unwrap_or("invalid");
    crate::debug_event!(
        "proxy.response_headers_received",
        request_id = &request_id,
        log_id = log_id,
        status_code = status_code.as_u16(),
        response_header_count = response_headers.len(),
        content_type = response_content_type(&response_headers),
        content_encoding = content_encoding,
    );
    let downstream_response_headers = build_response_headers(&response_headers);

    let body = if status_code.is_success() {
        read_complete_response_with_cancellation(
            response,
            cancellation,
            non_stream_response_limits,
            proxy_timeouts,
        )
        .await
        .map(NonStreamResponseBody::Complete)
    } else {
        capture_error_response_with_deadline(
            response,
            cancellation,
            proxy_timeouts,
            non_stream_response_limits,
            upstream_error_body_limit_bytes,
            artifact_store,
        )
        .await
        .map(NonStreamResponseBody::Captured)
    };
    let body = match body {
        Ok(body) => body,
        Err(read_failure) => {
            let proxy_error = read_failure.error;
            cancellation.try_terminate_error(&proxy_error);
            let completed_at = Utc::now().timestamp_millis();

            let mut context = evidence_context.lock().await;
            record_upstream_response_capture(
                &context.evidence,
                ready_failed_upstream_response_capture(
                    request_id.as_str(),
                    artifact_content_type,
                    read_failure.artifact_failure_code,
                    None,
                ),
            );
            context.request_url = Some(url.to_string());
            context.llm_status = Some(status_code);
            context.completed_at = Some(completed_at);
            context.overall_status = if proxy_error.code() == ProxyErrorCode::ClientCancelledError {
                RequestEvidenceStatus::Cancelled
            } else {
                RequestEvidenceStatus::Error
            };
            api_key_request_lease.release().await;

            return Err(ProxyRequestFailure {
                error: proxy_error,
                evidence_context: context.clone(),
                final_response_attempted: false,
            });
        }
    };
    let completed_at = Utc::now().timestamp_millis();

    if status_code.is_success() {
        let NonStreamResponseBody::Complete(complete_body) = body else {
            unreachable!("successful upstream response must use complete read mode")
        };
        let decompressed_body = complete_body.bytes;
        crate::debug_event!(
            "proxy.response_body_read",
            request_id = &request_id,
            log_id = log_id,
            raw_response_body_bytes = complete_body.raw_bytes,
            decoded_response_body_bytes = complete_body.decoded_bytes,
            content_encoding = complete_body.encoding.as_str(),
        );
        let output_image_count = match response_mode {
            ProxyResponseMode::Generation {
                upstream_protocol, ..
            } => serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                .ok()
                .and_then(|body| {
                    materialized_response_output_image_count(&body, upstream_protocol)
                }),
            ProxyResponseMode::Utility { .. } => None,
        };
        {
            let context = evidence_context.lock().await;
            record_upstream_response_capture(
                &context.evidence,
                complete_upstream_response_capture(
                    artifact_store,
                    request_id.as_str(),
                    artifact_content_type,
                    decompressed_body.clone(),
                    None,
                ),
            );
            observe_wire_usage(&context.evidence, response_mode, &decompressed_body, true);
            observe_reported_cost(
                &context.evidence,
                reported_cost_profile,
                &decompressed_body,
                completed_at,
            );
            observe_materialized_output_image_count(&context.evidence, output_image_count);
            observe_explicit_wire_outcome(&context.evidence, response_mode, &decompressed_body);
            context.evidence.mark_usage_final();
        }
        let is_generation_response = matches!(response_mode, ProxyResponseMode::Generation { .. });
        let mut utility_observation_degraded = false;
        let transformed = match response_mode {
            ProxyResponseMode::Generation {
                downstream_protocol,
                upstream_protocol,
            } => process_success_response_body_with_public_model_identity(
                transform_context,
                &decompressed_body,
                downstream_protocol,
                upstream_protocol,
                public_model_identity,
            ),
            ProxyResponseMode::Utility { kind, .. } => {
                let parsed = serde_json::from_slice::<serde_json::Value>(&decompressed_body).ok();
                if kind == UtilityResponseKind::GeminiCountTokens {
                    match parsed
                        .as_ref()
                        .ok_or(crate::proxy::utility::GeminiCountTokensObservationError::InvalidEnvelope)
                        .and_then(|value| observe_gemini_count_tokens_response(value))
                    {
                        Ok(observation) => {
                            let modalities = observation
                                .prompt_token_details
                                .iter()
                                .map(|detail| detail.modality.as_key())
                                .collect::<Vec<_>>()
                                .join(",");
                            crate::debug_event!(
                                "proxy.gemini_count_tokens_observed",
                                request_id = &request_id,
                                log_id = log_id,
                                total_tokens = observation.total_tokens,
                                cached_content_token_count = observation.cached_content_token_count,
                                modality_detail_count = observation.prompt_token_details.len(),
                                modalities = modalities,
                            );
                        }
                        Err(error) => {
                            utility_observation_degraded = true;
                            crate::warn_event!(
                                "proxy.gemini_count_tokens_observation_degraded",
                                request_id = &request_id,
                                log_id = log_id,
                                reason = error.as_key(),
                            );
                        }
                    }
                }
                Ok((
                    decompressed_body.clone(),
                    ResponseApplicationOutcome::Success,
                    Default::default(),
                ))
            }
        };
        let (final_body, application_outcome, mut transform_summary) = match transformed {
            Ok(output) => output,
            Err(failure) => {
                let proxy_error =
                    classify_transform_failure(&failure, response_visibility.current());
                cancellation.try_terminate_error(&proxy_error);
                let mut context = evidence_context.lock().await;
                context.request_url = Some(url.to_string());
                context.llm_status = Some(status_code);
                context.completed_at = Some(completed_at);
                context.overall_status = RequestEvidenceStatus::Error;
                apply_final_error_fact(&mut context, &proxy_error);
                record_non_stream_response_transform_diagnostics(
                    &context,
                    &failure.summary,
                    Some(&failure),
                );
                log_transform_failure(TransformSegmentV3::NonStreamResponse, &context, &failure);
                api_key_request_lease.release().await;
                return Err(ProxyRequestFailure {
                    error: proxy_error,
                    evidence_context: context.clone(),
                    final_response_attempted: false,
                });
            }
        };

        if utility_observation_degraded {
            let mut collector = TransformDiagnosticCollector::default();
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseObserve,
                semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                outcome: TransformOutcomeKind::ObservationDegraded,
                action: TransformAction::PassThrough,
                reason_code: TransformReasonCode::ObservationParseFailed,
                safe_summary: Some(TransformSafeSummary::from_bytes(&decompressed_body)),
            });
            transform_summary = collector.into_summary();
        }

        let mut context = evidence_context.lock().await;
        record_non_stream_response_transform_diagnostics(&context, &transform_summary, None);
        match application_outcome {
            ResponseApplicationOutcome::Success => {
                context
                    .evidence
                    .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Succeeded);
            }
            ResponseApplicationOutcome::Failed => {
                context
                    .evidence
                    .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Failed);
            }
            ResponseApplicationOutcome::Indeterminate => {}
        }
        let overall_status = match application_outcome {
            ResponseApplicationOutcome::Success => RequestEvidenceStatus::Success,
            ResponseApplicationOutcome::Failed | ResponseApplicationOutcome::Indeterminate => {
                RequestEvidenceStatus::Error
            }
        };
        finalize_non_streaming_evidence_context(
            &mut context,
            url,
            status_code,
            completed_at,
            overall_status.clone(),
        );
        if matches!(
            application_outcome,
            ResponseApplicationOutcome::Failed | ResponseApplicationOutcome::Indeterminate
        ) {
            let message = if application_outcome == ResponseApplicationOutcome::Failed {
                "Upstream returned a failed application terminal."
            } else {
                "Upstream response terminal outcome could not be confirmed."
            };
            let proxy_error = ProxyError::gateway(
                ProxyErrorCode::UpstreamResponseError,
                ExecutionStage::UpstreamResponse,
                response_visibility.current(),
                None,
                message,
            );
            apply_final_error_fact(&mut context, &proxy_error);
            crate::logging::log_proxy_error_event(
                "proxy.non_stream_application_error",
                Some(context.request_id.as_str()),
                Some(context.id),
                &proxy_error,
            );
        }
        if is_generation_response || utility_observation_degraded {
            log_transform_summary(
                TransformSegmentV3::NonStreamResponse,
                &context,
                &transform_summary,
            );
        }
        if matches!(application_outcome, ResponseApplicationOutcome::Success) {
            crate::debug_event!(
                "proxy.request_succeeded_debug",
                request_id = &context.request_id,
                log_id = context.id,
                model = &model_str,
                status_code = status_code.as_u16(),
                is_stream = false,
                latency_ms = completed_at.saturating_sub(context.request_received_at),
            );
        }

        let materialized = materialize_ready_response(
            artifact_store,
            &context.evidence,
            &context.request_id,
            response_mode.protocols().0,
            response_visibility.current(),
            DownstreamArtifactApplicability::Applicable,
            MaterializedHttpResponse::new(status_code, downstream_response_headers, final_body),
        );
        let response = match materialized.response {
            Some(response) => response,
            None => {
                let proxy_error = materialized
                    .terminal_error
                    .expect("failed final response materialization must carry a typed error");
                context.overall_status = RequestEvidenceStatus::Error;
                apply_final_error_fact(&mut context, &proxy_error);
                cancellation.try_terminate_error(&proxy_error);
                api_key_request_lease.release().await;
                return Err(ProxyRequestFailure {
                    error: proxy_error,
                    evidence_context: context.clone(),
                    final_response_attempted: true,
                });
            }
        };
        cancellation
            .timing()
            .mark_first_response_body(Utc::now().timestamp_millis(), tokio::time::Instant::now());
        response_visibility.advance_to(ResponseVisibility::HeadersCommitted);
        api_key_request_lease.release().await;
        Ok(ProxyRequestOutcome {
            response,
            evidence_context: context.clone(),
        })
    } else {
        let NonStreamResponseBody::Captured(captured_body) = body else {
            unreachable!("failed upstream response must use capture mode")
        };
        let disclosure_truncated = captured_body.truncated;
        let hard_limit = captured_body.hard_limit_reached.map(|limit| limit.as_str());
        let complete_usage_body = match &captured_body.artifact {
            UpstreamResponseArtifactBody::Complete { bytes, .. } => Some(bytes.clone()),
            UpstreamResponseArtifactBody::Failed { .. }
                if !captured_body.truncated && captured_body.hard_limit_reached.is_none() =>
            {
                Some(captured_body.captured.clone())
            }
            UpstreamResponseArtifactBody::Failed { .. } => None,
        };
        let decompressed_body = captured_body.captured;
        let artifact_capture = match captured_body.artifact {
            UpstreamResponseArtifactBody::Complete {
                bytes,
                plaintext_reservation,
            } => complete_upstream_response_capture(
                artifact_store,
                request_id.as_str(),
                artifact_content_type,
                bytes,
                Some(plaintext_reservation),
            ),
            UpstreamResponseArtifactBody::Failed {
                failure_code,
                original_size_bytes,
            } => ready_failed_upstream_response_capture(
                request_id.as_str(),
                artifact_content_type,
                failure_code,
                original_size_bytes,
            ),
        };
        let mut context = evidence_context.lock().await;
        record_upstream_response_capture(&context.evidence, artifact_capture);
        let complete_body_observed = complete_usage_body.is_some();
        if let Some(usage_body) = complete_usage_body {
            observe_wire_usage(&context.evidence, response_mode, &usage_body, true);
            observe_reported_cost(
                &context.evidence,
                reported_cost_profile,
                &usage_body,
                completed_at,
            );
        }
        if complete_body_observed {
            context
                .evidence
                .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Failed);
        } else {
            context
                .evidence
                .record_upstream_outcome_preserving_usage_finality(
                    cyder_domain::enums::UpstreamOutcome::Failed,
                );
        }
        crate::error_event!(
            "proxy.upstream_error_body",
            request_id = &context.request_id,
            status_code = status_code.as_u16(),
            log_id = context.id,
            response_body_bytes = decompressed_body.len(),
            raw_response_body_bytes = captured_body.raw_bytes,
            decoded_response_body_bytes = captured_body.decoded_bytes,
            response_body_truncated = disclosure_truncated,
            response_body_hard_limit = hard_limit,
            content_encoding = captured_body.encoding.as_str(),
            json_top_level_fields = json_top_level_field_count_from_bytes(&decompressed_body),
            content_type = response_content_type(&response_headers),
        );

        finalize_non_streaming_evidence_context(
            &mut context,
            url,
            status_code,
            completed_at,
            RequestEvidenceStatus::Error,
        );
        let proxy_error = classify_upstream_status_captured(
            status_code,
            response_headers.get(CONTENT_TYPE),
            &decompressed_body,
            upstream_error_body_limit_bytes,
            disclosure_truncated,
            ResponseVisibility::NotVisible,
        );
        cancellation.try_terminate_error(&proxy_error);
        api_key_request_lease.release().await;
        Err(ProxyRequestFailure {
            error: proxy_error,
            evidence_context: context.clone(),
            final_response_attempted: false,
        })
    }
}

enum NonStreamResponseBody {
    Complete(crate::service::upstream_response::CompleteResponseBody),
    Captured(crate::service::upstream_response::CapturedErrorBody),
}
