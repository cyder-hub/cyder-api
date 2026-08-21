use std::sync::Arc;

use axum::http::header::CONTENT_TYPE;
use chrono::Utc;

use super::{
    ProxyRequestFailure, ProxyRequestOutcome, ProxyResponseMode,
    client::{capture_error_response_with_deadline, read_complete_response_with_cancellation},
    response::{build_response_headers, process_success_response_body, response_content_type},
};
use crate::{
    config::{NonStreamResponseConfig, ProxyTimeoutConfig},
    proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker,
        cancellation::ProxyCancellationContext,
        classify_transform_failure, classify_upstream_status_captured,
        logging::{
            RequestEvidenceContext, RequestEvidenceStatus, log_transform_failure,
            log_transform_summary, log_upstream_usage_missing, log_usage_normalization_warnings,
        },
        response_materializer::{
            DownstreamArtifactApplicability, MaterializedHttpResponse, materialize_ready_response,
        },
        runtime::{
            api_key_lease::ApiKeyRequestLeaseFinalizer,
            log_writer::{apply_final_error_fact, finalize_non_streaming_evidence_context},
        },
        util::{json_top_level_field_count_from_bytes, parse_utility_usage_normalization},
        utility::{UtilityResponseKind, observe_gemini_count_tokens_response},
    },
    service::{
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequestV3, ArtifactContentEncodingV3,
            ArtifactContentTypeV3, ArtifactFailureCodeV3, ArtifactKindV3,
            ArtifactPlaintextReservation, ArtifactStore, FailedArtifactManifestInputV3,
        },
        cache::types::CacheCostCatalogVersion,
        request_evidence::{RequestEvidenceHandle, RequestRecordId, TransformSegmentV2},
        transform::{
            ResponseApplicationOutcome, TransformAction, TransformDiagnosticCollector,
            TransformDiagnosticFact, TransformFailure, TransformOutcomeKind,
            TransformOutcomeSummary, TransformPhase, TransformReasonCode, TransformSafeSummary,
            TransformSemanticUnit, diagnostics::upstream_usage_missing_summary,
            protocols_share_wire_format,
        },
        upstream_response::{
            UpstreamResponseArtifactBody, normalize_content_type, parse_content_encoding,
        },
    },
};
use tokio::sync::Mutex as TokioMutex;

fn upstream_response_content_type(headers: &reqwest::header::HeaderMap) -> ArtifactContentTypeV3 {
    let normalized = normalize_content_type(headers);
    ArtifactContentTypeV3::classify(
        normalized
            .as_ref()
            .map(|content_type| content_type.value.as_str()),
    )
}

fn ready_failed_upstream_response_capture(
    request_id: &str,
    content_type: ArtifactContentTypeV3,
    failure_code: ArtifactFailureCodeV3,
    original_size_bytes: Option<i64>,
) -> ArtifactCaptureHandle {
    ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV3 {
        request_id: RequestRecordId::parse(request_id)
            .expect("authenticated proxy request id must remain valid"),
        artifact_kind: ArtifactKindV3::UpstreamResponse,
        failure_code,
        content_type,
        content_encoding: ArtifactContentEncodingV3::Identity,
        original_size_bytes,
        captured_at: Utc::now().timestamp_millis().max(0),
    })
    .expect("typed upstream response failure must form an Artifact manifest")
}

fn complete_upstream_response_capture(
    artifact_store: &dyn ArtifactStore,
    request_id: &str,
    content_type: ArtifactContentTypeV3,
    bytes: bytes::Bytes,
    plaintext_reservation: Option<ArtifactPlaintextReservation>,
) -> ArtifactCaptureHandle {
    let original_size_bytes = i64::try_from(bytes.len()).ok();
    let request = ArtifactCaptureRequestV3::try_new(
        request_id,
        ArtifactKindV3::UpstreamResponse,
        content_type,
        ArtifactContentEncodingV3::Identity,
        bytes,
        Utc::now().timestamp_millis().max(0),
    );
    let Ok(request) = request else {
        crate::error_event!(
            "artifact.upstream_response_capture_contract_invalid",
            failure_code = ArtifactFailureCodeV3::WriterUnavailable.as_str(),
        );
        return ready_failed_upstream_response_capture(
            request_id,
            content_type,
            ArtifactFailureCodeV3::WriterUnavailable,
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
    if !evidence.record_artifact_capture(ArtifactKindV3::UpstreamResponse, capture) {
        crate::warn_event!(
            "artifact.upstream_response_capture_not_recorded",
            artifact_kind = ArtifactKindV3::UpstreamResponse.as_str(),
            reason = "duplicate_or_terminal",
        );
    }
}

fn record_non_stream_response_transform_diagnostics(
    context: &RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
    failure: Option<&TransformFailure>,
) -> bool {
    match context.evidence.record_transform_diagnostics(
        TransformSegmentV2::NonStreamResponse,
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
    cancellation: &ProxyCancellationContext,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    artifact_store: &dyn ArtifactStore,
    model_str: String,
    response: reqwest::Response,
    url: &str,
    cost_catalog_version: Option<&CacheCostCatalogVersion>,
    mut api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    response_mode: ProxyResponseMode,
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
            context.cost_catalog_version = cost_catalog_version.cloned();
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
        }
        let is_generation_response = matches!(response_mode, ProxyResponseMode::Generation { .. });
        let mut utility_observation_degraded = false;
        let transformed = match response_mode {
            ProxyResponseMode::Generation {
                downstream_protocol,
                upstream_protocol,
            } => process_success_response_body(
                &decompressed_body,
                downstream_protocol,
                upstream_protocol,
            ),
            ProxyResponseMode::Utility { kind, .. } => {
                let parsed = serde_json::from_slice::<serde_json::Value>(&decompressed_body).ok();
                let usage_normalization = (kind == UtilityResponseKind::Embeddings)
                    .then(|| {
                        parsed
                            .as_ref()
                            .and_then(|value| parse_utility_usage_normalization(value))
                    })
                    .flatten();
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
                    None,
                    usage_normalization,
                    ResponseApplicationOutcome::Success,
                    Default::default(),
                ))
            }
        };
        let (
            final_body,
            parsed_usage_info,
            parsed_usage_normalization,
            application_outcome,
            mut transform_summary,
        ) = match transformed {
            Ok(output) => output,
            Err(failure) => {
                let proxy_error =
                    classify_transform_failure(&failure, response_visibility.current());
                cancellation.try_terminate_error(&proxy_error);
                let mut context = evidence_context.lock().await;
                context.request_url = Some(url.to_string());
                context.llm_status = Some(status_code);
                context.completed_at = Some(completed_at);
                context.cost_catalog_version = cost_catalog_version.cloned();
                context.overall_status = RequestEvidenceStatus::Error;
                apply_final_error_fact(&mut context, &proxy_error);
                record_non_stream_response_transform_diagnostics(
                    &context,
                    &failure.summary,
                    Some(&failure),
                );
                log_transform_failure(TransformSegmentV2::NonStreamResponse, &context, &failure);
                api_key_request_lease.release().await;
                return Err(ProxyRequestFailure {
                    error: proxy_error,
                    evidence_context: context.clone(),
                    final_response_attempted: false,
                });
            }
        };

        let usage_missing = application_outcome == ResponseApplicationOutcome::Success
            && response_mode.expects_usage()
            && parsed_usage_normalization.is_none();
        if usage_missing && !is_generation_response {
            transform_summary = upstream_usage_missing_summary(TransformPhase::ResponseObserve);
        }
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
        let overall_status = match application_outcome {
            ResponseApplicationOutcome::Success | ResponseApplicationOutcome::SuccessUnbillable => {
                RequestEvidenceStatus::Success
            }
            ResponseApplicationOutcome::Failed | ResponseApplicationOutcome::Indeterminate => {
                RequestEvidenceStatus::Error
            }
        };
        let (logged_usage, logged_usage_normalization) =
            if overall_status == RequestEvidenceStatus::Success {
                (parsed_usage_info, parsed_usage_normalization)
            } else {
                (None, None)
            };
        finalize_non_streaming_evidence_context(
            &mut context,
            url,
            status_code,
            completed_at,
            if application_outcome == ResponseApplicationOutcome::SuccessUnbillable {
                None
            } else {
                cost_catalog_version
            },
            overall_status.clone(),
            logged_usage,
            logged_usage_normalization,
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
        if is_generation_response || usage_missing || utility_observation_degraded {
            log_transform_summary(
                TransformSegmentV2::NonStreamResponse,
                &context,
                &transform_summary,
            );
        }
        if usage_missing {
            log_upstream_usage_missing(&context, &model_str, status_code);
        }
        log_usage_normalization_warnings(&context, &model_str, status_code);
        if matches!(
            application_outcome,
            ResponseApplicationOutcome::Success | ResponseApplicationOutcome::SuccessUnbillable
        ) {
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
            cost_catalog_version,
            RequestEvidenceStatus::Error,
            None,
            None,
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
