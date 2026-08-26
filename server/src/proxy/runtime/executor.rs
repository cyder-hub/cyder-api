use std::sync::Arc;

use axum::{body::Body, http::HeaderMap, response::Response};
use bytes::Bytes;
use chrono::Utc;
use serde_json::Value;

use crate::{
    proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
        auth::admit_api_key_request_with_evidence,
        cancellation::ProxyCancellationContext,
        logging::{log_transform_failure, log_transform_summary},
        request_context::ProxyRequestContext,
        response_materializer::{DownstreamArtifactApplicability, materialize_error_response},
        runtime::{
            api_key_lease::ApiKeyRequestLeaseFinalizer,
            log_writer::{
                RequestEvidenceContextInput, finalize_request_failure_context,
                new_request_evidence_context, record_completion,
            },
            materializer::{
                apply_gateway_request_identity, apply_provider_authentication,
                materialize_generation_request, materialize_utility_request,
                preflight_generation_request,
            },
            request_patch::{
                record_runtime_request_patch_diagnostics, resolve_runtime_request_patch_trace,
            },
            route_resolver::ExecutionPlan,
            transport::send_materialized_request,
        },
        utility::{UtilityOperation, validate_utility_target},
    },
    schema::enum_def::{DownstreamProtocol, UpstreamProtocol},
    service::{
        app_state::AppState,
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactContentEncodingV4,
            ArtifactContentTypeV4, ArtifactKindV4, ArtifactStore,
        },
        cache::types::CacheApiKey,
        provider_credential::{
            ProviderCredentialError, ProviderCredentialSelectionOutcome,
            materialize_selected_provider_credential, select_provider_credential,
        },
        provider_http::normalize_provider_base_url,
        request_evidence::{
            DiagnosticDetailV3, ProviderKeySelectedDetailV1, ProviderKeySelectionFailedDetailV1,
            ProviderKeySelectionFailureV1, ProviderKeySelectionStrategyV1, ProviderKeySnapshot,
            RequestEvidenceHandle, TransformSegmentV3, normalize_url,
        },
        runtime::{GroupItemSelectionStrategy, ProviderKeySelectionFailure},
        transform::{TransformFailure, TransformOutcomeSummary, protocols_share_wire_format},
        upstream_profile::{SourceOperationError, UpstreamOperation, resolve_source_operation_url},
    },
};

fn capture_upstream_request_artifact(
    artifact_store: &dyn ArtifactStore,
    request_id: crate::service::request_evidence::RequestRecordId,
    final_body: &Bytes,
) -> Option<ArtifactCaptureHandle> {
    let capture_request = match ArtifactCaptureRequestV4::try_new(
        request_id.as_str(),
        ArtifactKindV4::UpstreamRequest,
        ArtifactContentTypeV4::Json,
        ArtifactContentEncodingV4::Identity,
        final_body.clone(),
        Utc::now().timestamp_millis().max(0),
    ) {
        Ok(request) => request,
        Err(error) => {
            crate::error_event!(
                "artifact.upstream_capture_contract_invalid",
                error = error.to_string(),
            );
            return None;
        }
    };
    Some(artifact_store.capture(capture_request))
}

#[derive(Debug, Clone)]
pub(in crate::proxy) enum RequestExecutionKind {
    Generation {
        downstream_protocol: DownstreamProtocol,
        is_stream: bool,
        data: Value,
    },
    Utility {
        operation: UtilityOperation,
        data: Value,
    },
}

pub(in crate::proxy) struct RequestExecutionInput {
    pub cancellation: ProxyCancellationContext,
    pub api_key: Arc<CacheApiKey>,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub kind: RequestExecutionKind,
}

async fn fail_before_send(
    app_state: &Arc<AppState>,
    mut context: crate::proxy::logging::RequestEvidenceContext,
    error: ProxyError,
) -> Result<Response<Body>, ProxyError> {
    let materialized = materialize_error_response(
        app_state.artifact_writer.as_ref(),
        &context.evidence,
        &context.request_id,
        context.downstream_protocol,
        DownstreamArtifactApplicability::Applicable,
        &error,
    );
    let terminal_error = materialized.terminal_error.unwrap_or_else(|| error.clone());
    finalize_request_failure_context(&mut context, &terminal_error);
    record_completion(app_state, context).await;
    match materialized.response {
        Some(response) => Ok(response),
        None => Err(terminal_error),
    }
}

fn provider_credential_proxy_error(error: ProviderCredentialError) -> ProxyError {
    let code = match error {
        ProviderCredentialError::RuntimeStateUnavailable => ProxyErrorCode::ServerError,
        ProviderCredentialError::NoEnabledCredential
        | ProviderCredentialError::CredentialUnavailable
        | ProviderCredentialError::VertexTokenUnavailable
        | ProviderCredentialError::ProxyRequiredButNotConfigured
        | ProviderCredentialError::UnsupportedProtocol
        | ProviderCredentialError::InvalidAuthHeader => ProxyErrorCode::ProviderConfigurationError,
    };
    ProxyError::gateway(
        code,
        ExecutionStage::Governance,
        ResponseVisibility::NotVisible,
        None,
        error.to_string(),
    )
}

fn provider_key_selection_strategy(
    strategy: GroupItemSelectionStrategy,
) -> ProviderKeySelectionStrategyV1 {
    match strategy {
        GroupItemSelectionStrategy::Queue => ProviderKeySelectionStrategyV1::Queue,
        GroupItemSelectionStrategy::Random => ProviderKeySelectionStrategyV1::Random,
    }
}

fn provider_key_selection_failure(
    failure: ProviderKeySelectionFailure,
) -> ProviderKeySelectionFailureV1 {
    match failure {
        ProviderKeySelectionFailure::NoEnabledKey => ProviderKeySelectionFailureV1::NoEnabledKey,
        ProviderKeySelectionFailure::RuntimeStateUnavailable => {
            ProviderKeySelectionFailureV1::RuntimeStateUnavailable
        }
    }
}

fn provider_key_selection_error(failure: ProviderKeySelectionFailure) -> ProviderCredentialError {
    match failure {
        ProviderKeySelectionFailure::NoEnabledKey => ProviderCredentialError::NoEnabledCredential,
        ProviderKeySelectionFailure::RuntimeStateUnavailable => {
            ProviderCredentialError::RuntimeStateUnavailable
        }
    }
}

fn record_provider_key_diagnostic(evidence: &RequestEvidenceHandle, detail: DiagnosticDetailV3) {
    let kind = detail.kind().as_str();
    match evidence.record_diagnostic(ExecutionStage::Materialize, detail) {
        Ok(true) => {}
        Ok(false) => crate::warn_event!(
            "persistence.request_diagnostic_not_recorded",
            event_kind = kind,
            reason = "collector_rejected_or_full",
        ),
        Err(error) => crate::error_event!(
            "persistence.request_diagnostic_invalid",
            event_kind = kind,
            error = error.to_string(),
        ),
    }
}

fn record_request_transform_diagnostics(
    context: &crate::proxy::logging::RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
    failure: Option<&TransformFailure>,
) -> bool {
    match context.evidence.record_transform_diagnostics(
        TransformSegmentV3::Request,
        protocols_share_wire_format(context.downstream_protocol, context.upstream_protocol),
        summary,
        failure,
    ) {
        Ok(true) => true,
        Ok(false) => {
            crate::warn_event!(
                "persistence.request_transform_diagnostic_not_recorded",
                segment = "REQUEST",
                reason = "duplicate_or_terminal",
            );
            false
        }
        Err(error) => {
            crate::error_event!(
                "persistence.request_transform_diagnostic_invalid",
                segment = "REQUEST",
                error = error.to_string(),
            );
            false
        }
    }
}

fn source_operation_proxy_error(
    operation: UpstreamOperation,
    error: SourceOperationError,
) -> ProxyError {
    let (code, stage) = match error {
        SourceOperationError::UnsupportedProfile
        | SourceOperationError::SourceDisabled
        | SourceOperationError::OperationDisabled => (
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
        ),
        SourceOperationError::MissingOperationConfiguration
        | SourceOperationError::InvalidTargetUrl(_) => (
            ProxyErrorCode::ProviderConfigurationError,
            ExecutionStage::Materialize,
        ),
    };
    let message = format!(
        "Source operation '{}' is unavailable: {error}",
        operation.as_key()
    );
    ProxyError::gateway(
        code,
        stage,
        ResponseVisibility::NotVisible,
        Some(message.clone()),
        message,
    )
}

fn request_source_operation(
    kind: &RequestExecutionKind,
    upstream_protocol: UpstreamProtocol,
) -> Option<UpstreamOperation> {
    match kind {
        RequestExecutionKind::Generation { .. }
            if upstream_protocol == UpstreamProtocol::Openai =>
        {
            Some(UpstreamOperation::ChatCompletions)
        }
        RequestExecutionKind::Utility { operation, .. } => operation.upstream_operation(),
        _ => None,
    }
}

pub(in crate::proxy) async fn execute_request(
    app_state: Arc<AppState>,
    input: RequestExecutionInput,
) -> Result<Response<Body>, ProxyError> {
    let RequestExecutionInput {
        cancellation,
        api_key,
        execution_plan,
        original_headers,
        request_context,
        mut kind,
    } = input;
    cancellation.set_stage(ExecutionStage::Governance);
    let mut target = execution_plan.target.clone();
    let downstream_protocol = match &kind {
        RequestExecutionKind::Generation {
            downstream_protocol,
            ..
        } => {
            debug_assert_eq!(*downstream_protocol, target.downstream_protocol);
            target.downstream_protocol
        }
        RequestExecutionKind::Utility { operation, .. } => {
            debug_assert_eq!(operation.downstream_protocol, target.downstream_protocol);
            target.downstream_protocol
        }
    };
    let mut evidence_context = new_request_evidence_context(RequestEvidenceContextInput {
        api_key: &api_key,
        target: &target,
        requested_model_name: &execution_plan.requested_name,
        base_requested_model_name: &execution_plan.base_requested_name,
        resolved_patch_suffix: execution_plan.resolved_patch_suffix.as_deref(),
        request_context: &request_context,
        downstream_protocol,
        selection_reason: target.selection_reason,
    });

    cancellation.set_stage(ExecutionStage::Capability);
    if let RequestExecutionKind::Utility { operation, .. } = &kind {
        if execution_plan.resolved_patch_suffix.is_some() {
            let message = format!(
                "Patch suffixes are only supported for generation requests; '{}' is a utility operation.",
                operation.name
            );
            return fail_before_send(
                &app_state,
                evidence_context,
                ProxyError::gateway(
                    ProxyErrorCode::UnsupportedCapabilityError,
                    ExecutionStage::Capability,
                    ResponseVisibility::NotVisible,
                    Some(message.clone()),
                    message,
                ),
            )
            .await;
        }
        if let Err(error) = validate_utility_target(
            operation,
            target.upstream_protocol,
            target.upstream_source.profile_type,
        ) {
            return fail_before_send(&app_state, evidence_context, error).await;
        }
    }

    cancellation.set_stage(ExecutionStage::Materialize);
    let mut normalized_source = (*target.upstream_source).clone();
    normalized_source.base_url = match normalize_provider_base_url(&target.upstream_source.base_url)
    {
        Ok(base_url) => base_url,
        Err(error) => {
            return fail_before_send(
                &app_state,
                evidence_context,
                ProxyError::gateway(
                    ProxyErrorCode::ProviderConfigurationError,
                    ExecutionStage::Materialize,
                    ResponseVisibility::NotVisible,
                    None,
                    format!(
                        "Upstream Source base URL is invalid and must be repaired before use: {error}"
                    ),
                ),
            )
            .await;
        }
    };
    target.upstream_source = Arc::new(normalized_source);
    evidence_context.set_source_base_url_snapshot(&target.upstream_source.base_url);

    let operation_url =
        if let Some(operation) = request_source_operation(&kind, target.upstream_protocol) {
            match resolve_source_operation_url(&target.upstream_source, operation) {
                Ok(url) => {
                    crate::debug_event!(
                        "proxy.source_operation_resolved",
                        source_id = target.upstream_source.id,
                        source_profile_type = format!("{:?}", target.upstream_source.profile_type),
                        source_base_url = &target.upstream_source.base_url,
                        operation = operation.as_key(),
                    );
                    Some(url)
                }
                Err(error) => {
                    return fail_before_send(
                        &app_state,
                        evidence_context,
                        source_operation_proxy_error(operation, error),
                    )
                    .await;
                }
            }
        } else {
            None
        };

    if let RequestExecutionKind::Generation {
        downstream_protocol,
        is_stream,
        data,
    } = &mut kind
    {
        cancellation.set_stage(ExecutionStage::Transform);
        match preflight_generation_request(
            &target,
            std::mem::take(data),
            *downstream_protocol,
            *is_stream,
        ) {
            Ok(transformed) => {
                record_request_transform_diagnostics(&evidence_context, &transformed.summary, None);
                log_transform_summary(
                    TransformSegmentV3::Request,
                    &evidence_context,
                    &transformed.summary,
                );
                *data = transformed.value;
            }
            Err(failure) => {
                record_request_transform_diagnostics(
                    &evidence_context,
                    &failure.transform_failure.summary,
                    Some(&failure.transform_failure),
                );
                log_transform_failure(
                    TransformSegmentV3::Request,
                    &evidence_context,
                    &failure.transform_failure,
                );
                return fail_before_send(&app_state, evidence_context, failure.proxy_error).await;
            }
        }
    }

    cancellation.set_stage(ExecutionStage::Patch);
    let request_patches = if matches!(&kind, RequestExecutionKind::Generation { .. }) {
        let request_patch_trace = resolve_runtime_request_patch_trace(
            &target.upstream_source,
            Some(target.model.id),
            target.requested_patch_suffix.clone(),
            execution_plan.request_patch_variants.as_slice(),
        );
        debug_assert_eq!(request_patch_trace.source_id, target.upstream_source.id);
        debug_assert_eq!(request_patch_trace.model_id, Some(target.model.id));
        debug_assert_eq!(
            request_patch_trace.profile_type,
            target.upstream_source.profile_type
        );
        debug_assert_eq!(
            request_patch_trace.suffix.as_deref(),
            target.requested_patch_suffix.as_deref()
        );
        debug_assert_eq!(
            request_patch_trace.layers.len(),
            if target.requested_patch_suffix.is_some() {
                4
            } else {
                2
            }
        );
        debug_assert!(
            request_patch_trace.explain.len() >= request_patch_trace.applied_rules.len(),
            "frozen Request Patch explain snapshot must cover applied Rules"
        );
        if let Err(error) = record_runtime_request_patch_diagnostics(
            &request_patch_trace,
            &evidence_context.evidence,
        ) {
            crate::error_event!(
                "persistence.request_patch_diagnostics_invalid",
                error = error.to_string(),
            );
        }
        if let Some(error) = request_patch_trace
            .execution_error(&target.provider.provider_key, &target.model.model_name)
        {
            return fail_before_send(&app_state, evidence_context, error).await;
        }
        request_patch_trace.applied_rules
    } else {
        debug_assert!(
            execution_plan.request_patch_variants.is_empty(),
            "Utility plans must not carry Request Patch variants"
        );
        Vec::new()
    };

    cancellation.set_stage(ExecutionStage::Materialize);
    let mut materialized = match kind {
        RequestExecutionKind::Generation {
            is_stream, data, ..
        } => match materialize_generation_request(
            &target,
            data,
            target.downstream_protocol,
            is_stream,
            &original_headers,
            &request_patches,
            operation_url.as_deref(),
        )
        .await
        {
            Ok(request) => request,
            Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
        },
        RequestExecutionKind::Utility { operation, data } => match materialize_utility_request(
            &target,
            &operation,
            data,
            &original_headers,
            operation_url.as_deref(),
        )
        .await
        {
            Ok(request) => request,
            Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
        },
    };
    let upstream_request_url = normalize_url(&materialized.final_url);
    if upstream_request_url.is_none() {
        crate::warn_event!(
            "persistence.request_record_normalization_rejected",
            field_kind = "upstream_request",
            reason = "invalid_or_unsafe",
        );
    }
    let upstream_request_recorded = evidence_context
        .evidence
        .record_upstream_request(Some("POST".to_string()), upstream_request_url);
    debug_assert!(
        upstream_request_recorded,
        "materialized upstream request facts must be recorded exactly once"
    );
    if let Some(artifact_capture) = capture_upstream_request_artifact(
        app_state.artifact_writer.as_ref(),
        evidence_context.evidence.request_record_id(),
        &materialized.final_body,
    ) && !evidence_context
        .evidence
        .record_artifact_capture(ArtifactKindV4::UpstreamRequest, artifact_capture)
    {
        crate::error_event!(
            "artifact.capture_slot_rejected",
            artifact_kind = ArtifactKindV4::UpstreamRequest.as_str(),
        );
    }

    if let Err(error) = app_state
        .infra
        .provider_client(target.upstream_source.use_proxy)
        .await
    {
        return fail_before_send(
            &app_state,
            evidence_context,
            ProxyError::gateway(
                ProxyErrorCode::ProviderConfigurationError,
                ExecutionStage::Materialize,
                ResponseVisibility::NotVisible,
                None,
                error.to_string(),
            ),
        )
        .await;
    }

    cancellation.set_stage(ExecutionStage::Governance);
    let request_lease =
        match admit_api_key_request_with_evidence(&app_state, &api_key, &evidence_context.evidence)
            .await
        {
            Ok(lease) => lease,
            Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
        };
    let mut request_lease = ApiKeyRequestLeaseFinalizer::new(
        &app_state,
        request_lease,
        request_context.request_id.clone(),
    );

    let selected_provider_credential =
        match select_provider_credential(&target.provider, &target.upstream_source, &app_state)
            .await
        {
            Ok(ProviderCredentialSelectionOutcome::Selected(credential)) => {
                record_provider_key_diagnostic(
                    &evidence_context.evidence,
                    DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                        strategy: provider_key_selection_strategy(credential.selection_strategy()),
                        eligible_count: credential.eligible_count(),
                        provider_key_id: credential.key_id(),
                    }),
                );
                credential
            }
            Ok(ProviderCredentialSelectionOutcome::Failed {
                strategy,
                eligible_count,
                failure,
            }) => {
                record_provider_key_diagnostic(
                    &evidence_context.evidence,
                    DiagnosticDetailV3::ProviderKeySelectionFailed(
                        ProviderKeySelectionFailedDetailV1 {
                            strategy: provider_key_selection_strategy(strategy),
                            eligible_count,
                            failure: provider_key_selection_failure(failure),
                        },
                    ),
                );
                request_lease.release().await;
                return fail_before_send(
                    &app_state,
                    evidence_context,
                    provider_credential_proxy_error(provider_key_selection_error(failure)),
                )
                .await;
            }
            Err(error) => {
                request_lease.release().await;
                return fail_before_send(
                    &app_state,
                    evidence_context,
                    provider_credential_proxy_error(error),
                )
                .await;
            }
        };
    let selected_provider_key_id = selected_provider_credential.key_id();
    let provider_key_recorded =
        evidence_context
            .evidence
            .record_provider_key(ProviderKeySnapshot {
                id: selected_provider_key_id,
                key_prefix: selected_provider_credential.key_prefix().to_string(),
                key_last4: selected_provider_credential.key_last4().to_string(),
            });
    debug_assert!(
        provider_key_recorded,
        "selected provider key identity must be recorded exactly once"
    );
    let provider_credential = match materialize_selected_provider_credential(
        selected_provider_credential,
        &target.upstream_source,
        &app_state,
    )
    .await
    {
        Ok(credential) => credential,
        Err(error) => {
            request_lease.release().await;
            return fail_before_send(
                &app_state,
                evidence_context,
                provider_credential_proxy_error(error),
            )
            .await;
        }
    };
    evidence_context.provider_api_key_id = Some(selected_provider_key_id);
    if let Err(error) = apply_provider_authentication(
        &mut materialized.final_headers,
        &target.upstream_source,
        target.upstream_protocol,
        &provider_credential,
    ) {
        request_lease.release().await;
        return fail_before_send(&app_state, evidence_context, error).await;
    }
    apply_gateway_request_identity(&mut materialized.final_headers, &request_context);

    evidence_context.request_url = Some(materialized.final_url.clone());

    match send_materialized_request(
        Arc::clone(&app_state),
        cancellation,
        evidence_context,
        materialized.final_url,
        materialized.final_body,
        materialized.final_headers,
        materialized.model_str,
        target.upstream_source.use_proxy,
        request_lease,
        materialized.response_mode,
        materialized.usage_profile,
        crate::service::billing_context::BillingDispatchTarget {
            api_key_id: api_key.id,
            billing_mode: target.model.billing_mode,
            rating: crate::service::rating_context::RatingDispatchTarget {
                provider_id: target.provider.id,
                model_id: target.model.id,
                model_kind: target.model.model_kind,
                upstream_source_id: target.upstream_source.id,
                rate_card_binding: target.model.rate_card_binding,
            },
        },
        target.upstream_source.reported_cost_profile,
        materialized.input_image_count,
        request_context.response_visibility.clone(),
    )
    .await
    {
        Ok(outcome) => {
            if !outcome.evidence_context.is_stream {
                record_completion(&app_state, outcome.evidence_context).await;
            }
            Ok(outcome.response)
        }
        Err(mut failure) => {
            if failure.final_response_attempted {
                finalize_request_failure_context(&mut failure.evidence_context, &failure.error);
                record_completion(&app_state, failure.evidence_context).await;
                Err(failure.error)
            } else {
                fail_before_send(&app_state, failure.evidence_context, failure.error).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use bytes::Bytes;

    use super::{
        capture_upstream_request_artifact, provider_credential_proxy_error,
        provider_key_selection_error, provider_key_selection_failure,
        provider_key_selection_strategy,
    };
    use crate::{
        proxy::{ExecutionStage, ProxyErrorCode},
        service::{
            artifact::{
                ArtifactCaptureHandle, ArtifactCaptureRequestPartsV4, ArtifactCaptureRequestV4,
                ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
                ArtifactInitialManifestV4, ArtifactKindV4, ArtifactStore,
                FailedArtifactManifestInputV4,
            },
            provider_credential::ProviderCredentialError,
            request_evidence::{
                ProviderKeySelectionFailureV1, ProviderKeySelectionStrategyV1, RequestRecordId,
            },
            runtime::{GroupItemSelectionStrategy, ProviderKeySelectionFailure},
        },
    };

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

    #[derive(Default)]
    struct RecordingArtifactStore {
        capture: Mutex<Option<ArtifactCaptureRequestPartsV4>>,
    }

    impl ArtifactStore for RecordingArtifactStore {
        fn try_reserve_plaintext(
            &self,
            _plaintext_bytes: usize,
        ) -> Result<crate::service::artifact::ArtifactPlaintextReservation, ArtifactFailureCodeV4>
        {
            Err(ArtifactFailureCodeV4::WriterUnavailable)
        }

        fn capture(&self, request: ArtifactCaptureRequestV4) -> ArtifactCaptureHandle {
            let parts = request.into_parts();
            let manifest = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: parts.request_id.clone(),
                artifact_kind: parts.artifact_kind,
                failure_code: ArtifactFailureCodeV4::WriterUnavailable,
                content_type: parts.content_type,
                content_encoding: parts.content_encoding,
                original_size_bytes: Some(parts.original_size_bytes),
                captured_at: parts.captured_at,
            })
            .expect("recording manifest should be valid");
            *self.capture.lock().unwrap() = Some(parts);
            ArtifactCaptureHandle::ready(manifest)
        }

        fn capture_with_plaintext_reservation(
            &self,
            request: ArtifactCaptureRequestV4,
            _reservation: crate::service::artifact::ArtifactPlaintextReservation,
        ) -> ArtifactCaptureHandle {
            self.capture(request)
        }
    }

    #[tokio::test]
    async fn upstream_capture_submits_the_same_reference_counted_transport_body() {
        let store = RecordingArtifactStore::default();
        let body = Bytes::from_static(br#"{"model":"upstream-model","messages":[]}"#);

        let handle = capture_upstream_request_artifact(
            &store,
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            &body,
        )
        .expect("typed capture request should form");
        let manifest = handle.resolve().await.unwrap();
        let captured = store.capture.lock().unwrap().take().unwrap();

        assert_eq!(captured.artifact_kind, ArtifactKindV4::UpstreamRequest);
        assert_eq!(captured.content_type, ArtifactContentTypeV4::Json);
        assert_eq!(
            captured.content_encoding,
            ArtifactContentEncodingV4::Identity
        );
        assert_eq!(captured.body, body);
        assert_eq!(captured.body.as_ptr(), body.as_ptr());
        assert_eq!(manifest.artifact_kind(), ArtifactKindV4::UpstreamRequest);
    }

    #[test]
    fn credential_runtime_state_outage_is_a_server_error() {
        let error =
            provider_credential_proxy_error(ProviderCredentialError::RuntimeStateUnavailable);

        assert_eq!(error.code(), ProxyErrorCode::ServerError);
        assert_eq!(error.stage(), ExecutionStage::Governance);
    }

    #[test]
    fn unusable_provider_credentials_remain_configuration_errors() {
        for credential_error in [
            ProviderCredentialError::NoEnabledCredential,
            ProviderCredentialError::CredentialUnavailable,
            ProviderCredentialError::VertexTokenUnavailable,
            ProviderCredentialError::ProxyRequiredButNotConfigured,
            ProviderCredentialError::UnsupportedProtocol,
            ProviderCredentialError::InvalidAuthHeader,
        ] {
            let error = provider_credential_proxy_error(credential_error);
            assert_eq!(error.code(), ProxyErrorCode::ProviderConfigurationError);
            assert_eq!(error.stage(), ExecutionStage::Governance);
        }
    }

    #[test]
    fn provider_key_selection_facts_map_exhaustively_without_message_parsing() {
        assert_eq!(
            provider_key_selection_strategy(GroupItemSelectionStrategy::Queue),
            ProviderKeySelectionStrategyV1::Queue
        );
        assert_eq!(
            provider_key_selection_strategy(GroupItemSelectionStrategy::Random),
            ProviderKeySelectionStrategyV1::Random
        );
        assert_eq!(
            provider_key_selection_failure(ProviderKeySelectionFailure::NoEnabledKey),
            ProviderKeySelectionFailureV1::NoEnabledKey
        );
        assert_eq!(
            provider_key_selection_error(ProviderKeySelectionFailure::NoEnabledKey),
            ProviderCredentialError::NoEnabledCredential
        );
        assert_eq!(
            provider_key_selection_failure(ProviderKeySelectionFailure::RuntimeStateUnavailable),
            ProviderKeySelectionFailureV1::RuntimeStateUnavailable
        );
        assert_eq!(
            provider_key_selection_error(ProviderKeySelectionFailure::RuntimeStateUnavailable),
            ProviderCredentialError::RuntimeStateUnavailable
        );
    }
}
