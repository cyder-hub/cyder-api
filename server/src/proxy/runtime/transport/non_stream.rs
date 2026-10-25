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
        build_response_headers, process_success_response_body_for_channel_api,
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
        utility::{
            UtilityResponseKind, observe_gemini_count_tokens_response,
            validate_newapi_utility_response, validate_openrouter_utility_response,
            validate_siliconflow_utility_response,
        },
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
    cyder_transform::wire_usage::{WireEvidenceSource, WireMeter},
    cyder_transform::{
        ResponseApplicationOutcome, TransformContext, TransformDiagnosticCollector,
        TransformDiagnosticFact, TransformFailure, TransformOutcomeSummary, TransformRunFactV23,
        TransformSafeSummary, TransformSideV23, materialized_response_output_image_count,
        merge_transform_summaries, observe_channel_images_usage_bytes,
        observe_channel_non_stream_generation_usage_bytes, observe_channel_utility_usage_bytes,
        observe_openai_embedding_usage_bytes, observe_openai_rerank_usage_bytes,
        protocols_share_wire_format,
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

async fn complete_upstream_response_capture(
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
            artifact_store
                .capture_with_plaintext_reservation_when_available(request, reservation)
                .await
        }
        None => artifact_store.capture_when_available(request).await,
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
    channel_api: &cyder_domain::channel::ChannelApiIdentity,
    body: &[u8],
    usage_required: bool,
) {
    let observation = match response_mode {
        ProxyResponseMode::Conversation { .. } => {
            observe_channel_non_stream_generation_usage_bytes(body, channel_api, usage_required)
        }
        ProxyResponseMode::Images {
            siliconflow: true, ..
        } => observe_channel_images_usage_bytes(body, channel_api).map(Some),
        ProxyResponseMode::Images { .. } => Ok(None),
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::Embeddings,
            ..
        } if matches!(
            channel_api.channel_type,
            cyder_domain::channel::ChannelType::Siliconflow
                | cyder_domain::channel::ChannelType::Openrouter
                | cyder_domain::channel::ChannelType::NewApi
        ) =>
        {
            observe_channel_utility_usage_bytes(body, channel_api).map(Some)
        }
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::Embeddings,
            ..
        } => observe_openai_embedding_usage_bytes(body)
            .map(Some)
            .map_err(Into::into),
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::Rerank,
            ..
        } if matches!(
            channel_api.channel_type,
            cyder_domain::channel::ChannelType::Siliconflow
                | cyder_domain::channel::ChannelType::Openrouter
                | cyder_domain::channel::ChannelType::NewApi
        ) =>
        {
            observe_channel_utility_usage_bytes(body, channel_api).map(Some)
        }
        ProxyResponseMode::Utility {
            kind: UtilityResponseKind::Rerank,
            ..
        } => observe_openai_rerank_usage_bytes(body)
            .map(Some)
            .map_err(Into::into),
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
            Err(_error) => {
                crate::error_event!("usage.wire_observation_invalid")
            }
        },
        Ok(None) => {}
        Err(_error) => {
            crate::error_event!("usage.wire_producer_failed")
        }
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
        WireMeter::ImageOutputCount,
        output_image_count,
        WireEvidenceSource::DerivedExact,
    ) {
        Ok(true) => {}
        Ok(false) => crate::warn_event!(
            "usage.materialized_response_observation_not_applied",
            reason = "missing_or_terminal_fact_draft",
        ),
        Err(_error) => crate::error_event!("usage.materialized_response_observation_invalid",),
    }
}

fn observe_native_v2_usage(
    evidence: &RequestEvidenceHandle,
    response_mode: ProxyResponseMode,
    channel_api: &cyder_domain::channel::ChannelApiIdentity,
    body: &[u8],
) {
    use cyder_domain::usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource,
        UsageAccountingRole, UsageComponentObservation, UsageObservationSemantics,
        UsageProducerProfileV2, UsageQuantitySource,
    };

    let observed = match response_mode {
        ProxyResponseMode::Images {
            cliproxyapi: true, ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            cyder_transform::cliproxyapi_images::CliproxyapiImagesResponse::parse(body)
                .ok()
                .and_then(|response| {
                    response
                        .usage_observation(identity, evidence.component_image_spec(1).as_ref())
                        .ok()
                })
        }),
        ProxyResponseMode::Images {
            siliconflow: true, ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            cyder_transform::siliconflow_images::SiliconflowImagesResponse::parse(body)
                .ok()
                .and_then(|response| {
                    response
                        .usage_observation(identity, evidence.component_image_spec(1).as_ref())
                        .ok()
                })
        }),
        ProxyResponseMode::Images {
            openrouter: true, ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            cyder_transform::openrouter_images::OpenrouterImagesResponse::parse(body)
                .ok()
                .and_then(|response| {
                    response
                        .usage_observation(identity, evidence.component_image_spec(1).as_ref())
                        .ok()
                })
        }),
        ProxyResponseMode::Images { xai: true, .. } => {
            evidence.usage_component_identity(1).and_then(|identity| {
                cyder_transform::xai_images::parse_xai_images_response(body)
                    .ok()
                    .and_then(|response| {
                        cyder_transform::images::observe_xai_images_usage(
                            identity,
                            &response,
                            evidence.component_image_spec(1).as_ref(),
                        )
                        .ok()
                    })
            })
        }
        ProxyResponseMode::Images { newapi: true, .. } => {
            evidence.usage_component_identity(1).and_then(|identity| {
                cyder_transform::newapi_images::parse_newapi_images_response(body)
                    .ok()
                    .and_then(|response| {
                        cyder_transform::images::observe_native_images_usage(
                            identity,
                            UsageProducerProfileV2::OpenAiImages,
                            &response,
                            evidence.component_image_spec(1).as_ref(),
                        )
                        .ok()
                    })
            })
        }
        ProxyResponseMode::Images {
            bridge_to_gemini: false,
            cliproxyapi: false,
            ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            cyder_transform::images::NativeImagesResponse::parse(body)
                .ok()
                .and_then(|response| {
                    cyder_transform::images::observe_native_images_usage(
                        identity,
                        UsageProducerProfileV2::OpenAiImages,
                        &response,
                        evidence.component_image_spec(1).as_ref(),
                    )
                    .ok()
                })
        }),
        ProxyResponseMode::Images {
            bridge_to_gemini: true,
            ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            cyder_transform::images_bridge::project_gemini_bridge_response(
                &serde_json::from_slice(body).ok()?,
                None,
            )
            .ok()?;
            let mut observation = UsageComponentObservation::new(
                identity,
                UsageProducerProfileV2::GeminiImagesBridge,
            )
            .ok()?;
            observation
                .observe_quantity(
                    IMAGE_OUTPUT_FINAL,
                    1,
                    UsageQuantitySource::GatewayObserved,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .ok()?;
            observation
                .observe_image_result(
                    ImageResultIdentity::new("gemini.images.bridge", "1").ok()?,
                    ImageResultClass::Final,
                    ImageResultSource::GatewayDecoded,
                    evidence.component_image_spec(1),
                    true,
                    false,
                )
                .ok()?;
            observation.observe_terminal();
            Some(observation)
        }),
        ProxyResponseMode::Conversation {
            native_image_output: true,
            upstream_protocol: cyder_domain::enums::UpstreamProtocol::Openai,
            ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            let response: serde_json::Value = serde_json::from_slice(body).ok()?;
            if channel_api.channel_type == cyder_domain::channel::ChannelType::NewApi {
                cyder_transform::newapi_images::validate_newapi_chat_images(&response).ok()?;
            }
            // These are occurrences in the captured image carrier, independent of provider Usage.
            let count = cyder_transform::materialized_response_output_image_count(
                &response,
                cyder_domain::enums::UpstreamProtocol::Openai,
            )?;
            let count = u64::try_from(count).ok()?;
            let mut observation = UsageComponentObservation::new(
                identity,
                UsageProducerProfileV2::OpenAiConversationImages,
            )
            .ok()?;
            observation
                .observe_quantity(
                    IMAGE_OUTPUT_FINAL,
                    count,
                    UsageQuantitySource::GatewayObserved,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .ok()?;
            for ordinal in 0..count {
                observation
                    .observe_image_result(
                        ImageResultIdentity::new("gateway.output", (ordinal + 1).to_string())
                            .ok()?,
                        ImageResultClass::Final,
                        ImageResultSource::GatewayDecoded,
                        None,
                        true,
                        false,
                    )
                    .ok()?;
            }
            observation.observe_terminal();
            Some(observation)
        }),
        ProxyResponseMode::Conversation {
            native_image_output: true,
            upstream_protocol: cyder_domain::enums::UpstreamProtocol::Gemini,
            ..
        } => evidence.usage_component_identity(1).and_then(|identity| {
            let response: serde_json::Value = serde_json::from_slice(body).ok()?;
            if channel_api.channel_type == cyder_domain::channel::ChannelType::NewApi {
                cyder_transform::gemini_images::validate_newapi_gemini_images(&response).ok()?;
            }
            let mut reducer = cyder_transform::gemini_images::GeminiNativeImageReducer::default();
            reducer.observe_chunk(&response).ok()?;
            reducer.usage_observation(identity).ok()
        }),
        _ => None,
    };
    if let Some(observed) = observed
        && !evidence.apply_native_usage_component(observed)
    {
        crate::warn_event!(
            "usage.native_component_not_applied",
            reason = "identity_mismatch_duplicate_or_terminal",
        );
    }

    if matches!(
        response_mode,
        ProxyResponseMode::Conversation {
            hosted_image_tool: true,
            ..
        }
    ) {
        let Some(identity) = evidence.usage_component_identity(2) else {
            crate::error_event!("usage.hosted_image_tool_identity_missing");
            return;
        };
        let Some(response) = serde_json::from_slice(body).ok() else {
            crate::error_event!("usage.hosted_image_tool_response_invalid");
            return;
        };
        if matches!(
            channel_api.channel_type,
            cyder_domain::channel::ChannelType::Xai | cyder_domain::channel::ChannelType::NewApi
        ) && cyder_transform::responses_image_tool::validate_xai_image_tool_response(&response)
            .is_err()
        {
            crate::error_event!("usage.xai_image_tool_response_invalid");
            return;
        }
        let mut reducer =
            cyder_transform::responses_image_tool::ResponsesImageToolReducer::default();
        match reducer
            .observe_non_stream_response(&response)
            .and_then(|_| {
                reducer.usage_observation(identity, evidence.component_image_spec(2).as_ref())
            }) {
            Ok(observation) => {
                if !evidence.apply_native_usage_component(observation) {
                    crate::warn_event!(
                        "usage.hosted_image_tool_component_not_applied",
                        reason = "identity_mismatch_duplicate_or_terminal",
                    );
                }
            }
            Err(_) => crate::error_event!("usage.hosted_image_tool_response_invalid"),
        }
    }
}

fn observe_explicit_wire_outcome(
    evidence: &RequestEvidenceHandle,
    response_mode: ProxyResponseMode,
    body: &[u8],
) {
    let ProxyResponseMode::Conversation {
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

fn completed_response_transform(fact: TransformRunFactV23) -> TransformOutcomeSummary {
    let mut summary = TransformOutcomeSummary::default();
    summary.record_run_fact_v23(TransformSideV23::Response, fact);
    summary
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
        Err(_error) => {
            crate::error_event!(
                "persistence.non_stream_response_transform_diagnostic_invalid",
                segment = "NON_STREAM_RESPONSE",
            );
            false
        }
    }
}

pub(super) async fn handle_non_streaming_response(
    transform_context: &TransformContext,
    sensitive_service: &crate::service::sensitive_content::SensitiveContentService,
    cancellation: &ProxyCancellationContext,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    artifact_store: &dyn ArtifactStore,
    public_model_identity: Option<&str>,
    channel_api: cyder_domain::channel::ChannelApiIdentity,
    response: reqwest::Response,
    url: &str,
    mut api_key_request_lease: ApiKeyRequestLeaseFinalizer,
    response_mode: ProxyResponseMode,
    upstream_error_body_limit_bytes: usize,
    non_stream_response_limits: &NonStreamResponseConfig,
    response_visibility: ResponseVisibilityTracker,
    proxy_timeouts: &ProxyTimeoutConfig,
) -> Result<ProxyRequestOutcome, ProxyRequestFailure> {
    let _sensitive_release = crate::proxy::runtime::sensitive_content::SensitiveContentReleaseGuard(
        evidence_context.lock().await.sensitive_content.clone(),
    );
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
    let mut downstream_response_headers = build_response_headers(&response_headers);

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
            context.overall_status = if proxy_error.code().is_cancellation() {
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
            ProxyResponseMode::Conversation { .. }
                if matches!(
                    channel_api.channel_type,
                    cyder_domain::channel::ChannelType::Deepseek
                        | cyder_domain::channel::ChannelType::Clinepass
                ) =>
            {
                None
            }
            ProxyResponseMode::Conversation {
                upstream_protocol,
                native_image_output,
                hosted_image_tool,
                ..
            } => serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                .ok()
                .and_then(|body| {
                    if hosted_image_tool
                        && matches!(
                            channel_api.channel_type,
                            cyder_domain::channel::ChannelType::Xai
                                | cyder_domain::channel::ChannelType::NewApi
                        )
                    {
                        cyder_transform::responses_image_tool::validate_xai_image_tool_response(
                            &body,
                        )
                        .ok()?;
                    }
                    if channel_api.channel_type == cyder_domain::channel::ChannelType::NewApi {
                        let count = match channel_api.api_id {
                            cyder_domain::channel::ChannelApiId::ChatCompletions => {
                                cyder_transform::newapi_images::validate_newapi_chat_images(&body)
                                    .ok()?
                            }
                            cyder_domain::channel::ChannelApiId::GenerateContent => {
                                cyder_transform::gemini_images::validate_newapi_gemini_images(&body)
                                    .ok()?
                            }
                            _ => 0,
                        };
                        if count > 0 && !native_image_output {
                            return None;
                        }
                    }
                    materialized_response_output_image_count(&body, upstream_protocol)
                }),
            ProxyResponseMode::Utility { .. } => None,
            ProxyResponseMode::Images {
                bridge_to_gemini,
                cliproxyapi,
                siliconflow,
                openrouter,
                xai,
                newapi,
                ..
            } => {
                if bridge_to_gemini {
                    serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                        .ok()
                        .and_then(|response| {
                            cyder_transform::images_bridge::project_gemini_bridge_response(
                                &response, None,
                            )
                            .ok()
                        })
                        .map(|_| 1)
                } else if cliproxyapi {
                    cyder_transform::cliproxyapi_images::CliproxyapiImagesResponse::parse(
                        &decompressed_body,
                    )
                    .ok()
                    .and_then(|response| i64::try_from(response.output_count()).ok())
                } else if siliconflow {
                    cyder_transform::siliconflow_images::SiliconflowImagesResponse::parse(
                        &decompressed_body,
                    )
                    .ok()
                    .and_then(|response| i64::try_from(response.output_count()).ok())
                } else if openrouter {
                    cyder_transform::openrouter_images::OpenrouterImagesResponse::parse(
                        &decompressed_body,
                    )
                    .ok()
                    .and_then(|response| i64::try_from(response.output_count()).ok())
                } else if xai {
                    cyder_transform::xai_images::parse_xai_images_response(&decompressed_body)
                        .ok()
                        .and_then(|response| i64::try_from(response.data.len()).ok())
                } else if newapi {
                    cyder_transform::newapi_images::parse_newapi_images_response(&decompressed_body)
                        .ok()
                        .and_then(|response| i64::try_from(response.data.len()).ok())
                } else {
                    cyder_transform::images::NativeImagesResponse::parse(&decompressed_body)
                        .ok()
                        .and_then(|response| i64::try_from(response.data.len()).ok())
                }
            }
        };
        let upstream_response_capture = complete_upstream_response_capture(
            artifact_store,
            request_id.as_str(),
            artifact_content_type,
            decompressed_body.clone(),
            None,
        )
        .await;
        {
            let context = evidence_context.lock().await;
            record_upstream_response_capture(&context.evidence, upstream_response_capture);
            observe_wire_usage(
                &context.evidence,
                response_mode,
                &channel_api,
                &decompressed_body,
                true,
            );
            if !matches!(
                response_mode,
                ProxyResponseMode::Images {
                    siliconflow: true,
                    ..
                }
            ) {
                observe_materialized_output_image_count(&context.evidence, output_image_count);
            }
            observe_native_v2_usage(
                &context.evidence,
                response_mode,
                &channel_api,
                &decompressed_body,
            );
            observe_explicit_wire_outcome(&context.evidence, response_mode, &decompressed_body);
            context.evidence.mark_usage_final();
        }
        let is_generation_response = matches!(
            response_mode,
            ProxyResponseMode::Conversation { .. } | ProxyResponseMode::Images { .. }
        );
        let mut utility_observation_degraded = false;
        let mut buffered_images_json_to_sse = false;
        evidence_context
            .lock()
            .await
            .evidence
            .record_transform_run_fact(TransformSideV23::Response, TransformRunFactV23::Entered);
        let transformed = match response_mode {
            ProxyResponseMode::Conversation {
                downstream_protocol,
                hosted_image_tool,
                native_image_output,
                ..
            } => {
                let invalid_newapi_chat = if channel_api.channel_type
                    == cyder_domain::channel::ChannelType::NewApi
                    && channel_api.api_id == cyder_domain::channel::ChannelApiId::ChatCompletions
                {
                    let image_count =
                        serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                            .ok()
                            .and_then(|value| {
                                cyder_transform::newapi_images::validate_newapi_chat_images(&value)
                                    .ok()
                            });
                    image_count.is_none()
                        || image_count.is_some_and(|count| count > 0 && !native_image_output)
                } else {
                    false
                };
                let invalid_newapi_gemini = if channel_api.channel_type
                    == cyder_domain::channel::ChannelType::NewApi
                    && channel_api.api_id == cyder_domain::channel::ChannelApiId::GenerateContent
                {
                    !serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                        .ok()
                        .and_then(|value| {
                            cyder_transform::gemini_images::validate_newapi_gemini_images(&value)
                                .ok()
                        })
                        .is_some_and(|count| count == 0 || native_image_output)
                } else {
                    false
                };
                let invalid_image_tool = if hosted_image_tool
                    && matches!(
                        channel_api.channel_type,
                        cyder_domain::channel::ChannelType::Xai
                            | cyder_domain::channel::ChannelType::NewApi
                    ) {
                    !serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                        .ok()
                        .is_some_and(|value| {
                            cyder_transform::responses_image_tool::validate_xai_image_tool_response(
                                &value,
                            )
                            .is_ok()
                        })
                } else {
                    false
                };
                if invalid_newapi_chat || invalid_newapi_gemini || invalid_image_tool {
                    Err(cyder_transform::transform_failure(
                        cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                        cyder_domain::request_evidence::TransformPhase::ResponseDecode,
                        cyder_domain::request_evidence::TransformSemanticUnit::ResponseEnvelope,
                        cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                        Some(cyder_transform::TransformSafeSummary::from_bytes(
                            &decompressed_body,
                        )),
                    ))
                } else {
                    process_success_response_body_for_channel_api(
                        transform_context,
                        &decompressed_body,
                        downstream_protocol,
                        &channel_api,
                        public_model_identity,
                    )
                }
            }
            ProxyResponseMode::Utility { kind, .. } => {
                let parsed = serde_json::from_slice::<serde_json::Value>(&decompressed_body).ok();
                let utility_response_valid = match channel_api.channel_type {
                    cyder_domain::channel::ChannelType::Siliconflow => parsed
                        .as_ref()
                        .is_some_and(|value| validate_siliconflow_utility_response(value, kind)),
                    cyder_domain::channel::ChannelType::Openrouter => parsed
                        .as_ref()
                        .is_some_and(|value| validate_openrouter_utility_response(value, kind)),
                    cyder_domain::channel::ChannelType::NewApi => parsed
                        .as_ref()
                        .is_some_and(|value| validate_newapi_utility_response(value, kind)),
                    _ => true,
                };
                if matches!(
                    kind,
                    UtilityResponseKind::Embeddings | UtilityResponseKind::Rerank
                ) && !utility_response_valid
                {
                    Err(cyder_transform::transform_failure(
                        cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                        cyder_domain::request_evidence::TransformPhase::ResponseDecode,
                        cyder_domain::request_evidence::TransformSemanticUnit::ResponseEnvelope,
                        cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                        Some(cyder_transform::TransformSafeSummary::from_bytes(
                            &decompressed_body,
                        )),
                    ))
                } else {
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
                        completed_response_transform(TransformRunFactV23::PassthroughCompleted),
                    ))
                }
            }
            ProxyResponseMode::Images {
                operation,
                bridge_to_gemini,
                cliproxyapi,
                siliconflow,
                openrouter,
                xai,
                newapi,
                is_stream,
                ..
            } => {
                let projected = if bridge_to_gemini {
                    serde_json::from_slice::<serde_json::Value>(&decompressed_body)
                        .map_err(|_| ())
                        .and_then(|response| {
                            cyder_transform::images_bridge::project_gemini_bridge_response(
                                &response, None,
                            )
                            .map_err(|_| ())
                        })
                } else if cliproxyapi {
                    cyder_transform::cliproxyapi_images::CliproxyapiImagesResponse::parse(
                        &decompressed_body,
                    )
                    .map(|_| decompressed_body.clone())
                    .map_err(|_| ())
                } else if siliconflow {
                    cyder_transform::siliconflow_images::SiliconflowImagesResponse::parse(
                        &decompressed_body,
                    )
                    .and_then(|response| response.project_openai(completed_at / 1_000))
                    .map_err(|_| ())
                } else if openrouter {
                    // The generic image DTO has no media type, so this contract
                    // projects its own body: every payload keeps its encoded
                    // bytes and the platform's real (or absent) media type.
                    cyder_transform::openrouter_images::OpenrouterImagesResponse::parse(
                        &decompressed_body,
                    )
                    .and_then(|response| {
                        if is_stream {
                            // Some providers ignore `stream:true` and answer with
                            // one buffered JSON body. The gateway already read it
                            // once inside the non-stream limits, so it converts
                            // the same response into the Images terminal SSE the
                            // caller asked for instead of dispatching again.
                            buffered_images_json_to_sse = true;
                            response.project_terminal_sse()
                        } else {
                            response.project_openai(completed_at / 1_000)
                        }
                    })
                    .map_err(|_| ())
                } else if xai {
                    cyder_transform::xai_images::parse_xai_images_response(&decompressed_body)
                        .map(|_| decompressed_body.clone())
                        .map_err(|_| ())
                } else if newapi {
                    cyder_transform::newapi_images::parse_newapi_images_response(&decompressed_body)
                        .and_then(|response| {
                            if is_stream {
                                buffered_images_json_to_sse = true;
                                cyder_transform::newapi_images::project_newapi_terminal_sse(
                                    &response, operation,
                                )
                            } else {
                                Ok(decompressed_body.clone())
                            }
                        })
                        .map_err(|_| ())
                } else {
                    cyder_transform::images::NativeImagesResponse::parse(&decompressed_body)
                        .map(|_| decompressed_body.clone())
                        .map_err(|_| ())
                };
                match projected {
                    Ok(body) => Ok((
                        body,
                        ResponseApplicationOutcome::Success,
                        completed_response_transform(
                            if bridge_to_gemini
                                || siliconflow
                                || openrouter
                                || (newapi && is_stream)
                            {
                                TransformRunFactV23::ConversionCompleted
                            } else {
                                TransformRunFactV23::PassthroughCompleted
                            },
                        ),
                    )),
                    Err(_) => Err(cyder_transform::transform_failure(
                        cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                        cyder_domain::request_evidence::TransformPhase::ResponseDecode,
                        cyder_domain::request_evidence::TransformSemanticUnit::ResponseEnvelope,
                        cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                        Some(cyder_transform::TransformSafeSummary::from_bytes(
                            &decompressed_body,
                        )),
                    )),
                }
            }
        };
        let (mut final_body, application_outcome, mut transform_summary) = match transformed {
            Ok(output) => output,
            Err(failure) => {
                let proxy_error =
                    classify_transform_failure(&failure, response_visibility.current());
                cancellation.try_terminate_error(&proxy_error);
                let mut context = evidence_context.lock().await;
                if failure.reason_code == TransformReasonCode::UpstreamApplicationFailed {
                    context
                        .evidence
                        .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Failed);
                }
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

        {
            let context = evidence_context.lock().await;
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
        }
        let sensitive = evidence_context.lock().await.sensitive_content.clone();
        if let Some(sensitive) = sensitive {
            match sensitive
                .restore_body(
                    sensitive_service,
                    final_body,
                    response_mode.protocols().0,
                    non_stream_response_limits.decoded_body_limit_bytes,
                    &cancellation,
                    response_visibility.current(),
                )
                .await
            {
                Ok(body) => final_body = body,
                Err(proxy_error) => {
                    cancellation.try_terminate_error(&proxy_error);
                    let mut context = evidence_context.lock().await;
                    context.request_url = Some(url.to_string());
                    context.llm_status = Some(status_code);
                    context.completed_at = Some(completed_at);
                    context.overall_status = if proxy_error.code().is_cancellation() {
                        RequestEvidenceStatus::Cancelled
                    } else {
                        RequestEvidenceStatus::Error
                    };
                    apply_final_error_fact(&mut context, &proxy_error);
                    record_non_stream_response_transform_diagnostics(
                        &context,
                        &transform_summary,
                        None,
                    );
                    api_key_request_lease.release().await;
                    return Err(ProxyRequestFailure {
                        error: proxy_error,
                        evidence_context: context.clone(),
                        final_response_attempted: false,
                    });
                }
            }
        }
        if buffered_images_json_to_sse {
            downstream_response_headers.insert(
                CONTENT_TYPE,
                axum::http::HeaderValue::from_static("text/event-stream"),
            );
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
            transform_summary =
                merge_transform_summaries([transform_summary, collector.into_summary()]);
        }

        let mut context = evidence_context.lock().await;
        record_non_stream_response_transform_diagnostics(&context, &transform_summary, None);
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
                context.downstream_protocol,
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
        let materialized = materialize_ready_response(
            artifact_store,
            &context.evidence,
            &context.request_id,
            response_mode.protocols().0,
            response_visibility.current(),
            DownstreamArtifactApplicability::Applicable,
            MaterializedHttpResponse::new(status_code, downstream_response_headers, final_body),
        )
        .await;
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
            } => {
                complete_upstream_response_capture(
                    artifact_store,
                    request_id.as_str(),
                    artifact_content_type,
                    bytes,
                    Some(plaintext_reservation),
                )
                .await
            }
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
            observe_wire_usage(
                &context.evidence,
                response_mode,
                &channel_api,
                &usage_body,
                true,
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
