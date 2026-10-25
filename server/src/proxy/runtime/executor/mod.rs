use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactKindV4, TransformSegmentV3,
};
use std::sync::Arc;

use axum::{body::Body, http::HeaderMap, response::Response};
use bytes::Bytes;
use chrono::Utc;
use serde_json::Value;

use {
    crate::proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
        auth::admit_api_key_request_with_evidence,
        cancellation::ProxyCancellationContext,
        logging::log_transform_summary,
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
                materialize_images_request_observed, materialize_utility_request,
                prepare_generation_request_observed,
            },
            request_patch::{
                record_runtime_request_patch_diagnostics, runtime_request_patch_trace_from_plan,
            },
            route_resolver::ExecutionPlan,
            transport::send_materialized_request,
        },
        utility::UtilityOperation,
    },
    crate::service::{
        app_state::AppState,
        artifact::{ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactStore},
        cache::types::CacheApiKey,
        provider_credential::{ProviderCredentialError, materialize_selected_provider_credential},
    },
    cyder_domain::enums::{DownstreamProtocol, RequestOperation},
    cyder_transform::images::{ImagesRequest, MultipartAttachment},
};

async fn capture_upstream_request_artifact(
    artifact_store: &dyn ArtifactStore,
    request_id: cyder_domain::request_evidence::RequestRecordId,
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
        Err(_error) => {
            crate::error_event!("artifact.upstream_capture_contract_invalid",);
            return None;
        }
    };
    Some(artifact_store.capture_when_available(capture_request).await)
}

#[derive(Debug, Clone)]
pub(in crate::proxy) enum RequestExecutionKind {
    Conversation {
        downstream_protocol: DownstreamProtocol,
        is_stream: bool,
        data: Value,
    },
    Utility {
        operation: UtilityOperation,
        data: Value,
    },
    Images {
        operation: RequestOperation,
        request: ImagesRequest,
        raw_body: Bytes,
        attachments: Vec<MultipartAttachment>,
        content_type: String,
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
    if let Some(sensitive) = &context.sensitive_content {
        sensitive.release();
    }
    let materialized = materialize_error_response(
        app_state.artifact_writer().as_ref(),
        &context.evidence,
        &context.request_id,
        context.downstream_protocol,
        DownstreamArtifactApplicability::Applicable,
        &error,
    )
    .await;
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
        | ProviderCredentialError::InvalidAuthHeader
        | ProviderCredentialError::DeadlineExceeded => ProxyErrorCode::ProviderConfigurationError,
    };
    ProxyError::gateway(
        code,
        ExecutionStage::Governance,
        ResponseVisibility::NotVisible,
        None,
        error.to_string(),
    )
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
        kind,
    } = input;
    let ExecutionPlan {
        operation,
        requested_name,
        base_requested_name,
        resolved_patch_suffix,
        logical_model,
        public_model_identity,
        target,
        ..
    } = execution_plan;
    let _ = request_context.observation().attach_execution_target(
        logical_model.as_ref().map(|logical| logical.id),
        target.frozen_channel_api.provider_id(),
        target.frozen_channel_api.model_id(),
        target.frozen_channel_api.api(),
    );
    cancellation.set_stage(ExecutionStage::Governance);
    let downstream_protocol = match &kind {
        RequestExecutionKind::Conversation {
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
        RequestExecutionKind::Images { .. } => DownstreamProtocol::Openai,
    };
    let mut evidence_context = new_request_evidence_context(RequestEvidenceContextInput {
        api_key: &api_key,
        target: &target,
        requested_model_name: &requested_name,
        base_requested_model_name: &base_requested_name,
        resolved_patch_suffix: resolved_patch_suffix.as_deref(),
        request_context: &request_context,
        downstream_protocol,
    });

    if matches!(&kind, RequestExecutionKind::Conversation { .. }) {
        cancellation.set_stage(ExecutionStage::Transform);
        let summary = target
            .channel_api
            .generation_summary()
            .expect("generation plan must freeze one Transform summary");
        log_transform_summary(TransformSegmentV3::Request, &evidence_context, summary);
    }

    cancellation.set_stage(ExecutionStage::Patch);
    if let Some(evaluation) = target.channel_api.request_patch() {
        let request_patch_trace = runtime_request_patch_trace_from_plan(evaluation);
        if let Err(_error) = record_runtime_request_patch_diagnostics(
            &request_patch_trace,
            &evidence_context.evidence,
        ) {
            crate::error_event!("persistence.request_patch_diagnostics_invalid",);
        }
        debug_assert!(request_patch_trace.executable);
    }

    cancellation.set_stage(ExecutionStage::Materialize);
    let mut materialized = match kind {
        RequestExecutionKind::Conversation { is_stream, .. } => {
            let Some(evaluation) = evidence_context.evidence.sensitive_evaluation() else {
                return fail_before_send(
                    &app_state,
                    evidence_context,
                    super::sensitive_content::missing_user_error(),
                )
                .await;
            };
            let sensitive = match super::sensitive_content::RequestSensitiveContent::from_evaluation(
                evaluation,
                target.frozen_channel_api.provider_id(),
            ) {
                Ok(sensitive) => sensitive,
                Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
            };
            evidence_context.sensitive_content = Some(Arc::clone(&sensitive));
            if let Err(error) = sensitive
                .freeze(app_state.sensitive_content().as_ref(), &cancellation)
                .await
            {
                return fail_before_send(&app_state, evidence_context, error).await;
            }
            match prepare_generation_request_observed(
                &target,
                is_stream,
                &original_headers,
                Some(&evidence_context.evidence),
            )
            .await
            {
                Ok(mut prepared) => {
                    let body = prepared.take_body();
                    match sensitive
                        .protect_body(
                            app_state.sensitive_content().as_ref(),
                            body,
                            target.channel_api.identity(),
                            target.downstream_protocol,
                            app_state.max_body_size(),
                            &cancellation,
                        )
                        .await
                    {
                        Ok(bytes) => prepared.finish(bytes),
                        Err(error) => {
                            return fail_before_send(&app_state, evidence_context, error).await;
                        }
                    }
                }
                Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
            }
        }
        RequestExecutionKind::Utility { operation, data } => {
            evidence_context.evidence.record_transform_run_fact(
                cyder_transform::TransformSideV23::Request,
                cyder_transform::TransformRunFactV23::Entered,
            );
            match materialize_utility_request(&target, &operation, data, &original_headers).await {
                Ok(request) => {
                    evidence_context.evidence.record_transform_run_fact(
                        cyder_transform::TransformSideV23::Request,
                        cyder_transform::TransformRunFactV23::PassthroughCompleted,
                    );
                    request
                }
                Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
            }
        }
        RequestExecutionKind::Images {
            operation: _,
            request,
            raw_body: _,
            attachments,
            content_type: _,
        } => match materialize_images_request_observed(
            &target,
            &request,
            &attachments,
            &original_headers,
            app_state.max_body_size(),
            Some(&evidence_context.evidence),
        )
        .await
        {
            Ok(request) => request,
            Err(error) => return fail_before_send(&app_state, evidence_context, error).await,
        },
    };
    let upstream_request_url =
        cyder_domain::request_evidence::v22::CapturedUrlV22::capture(&materialized.final_url).ok();
    if upstream_request_url.is_none() {
        crate::warn_event!(
            "persistence.request_record_normalization_rejected",
            field_kind = "upstream_request",
            reason = "invalid_or_unsafe",
        );
    }
    let upstream_request_recorded = evidence_context.evidence.record_upstream_request(
        Some(materialized.channel_target.method().as_str().to_string()),
        upstream_request_url,
    );
    debug_assert!(
        upstream_request_recorded,
        "materialized upstream request facts must be recorded exactly once"
    );
    if let Some(artifact_capture) = capture_upstream_request_artifact(
        app_state.artifact_writer().as_ref(),
        evidence_context.evidence.request_record_id(),
        &materialized.final_body,
    )
    .await
        && !evidence_context
            .evidence
            .record_artifact_capture(ArtifactKindV4::UpstreamRequest, artifact_capture)
    {
        crate::error_event!(
            "artifact.capture_slot_rejected",
            artifact_kind = ArtifactKindV4::UpstreamRequest.as_str(),
        );
    }

    if let Err(error) = app_state
        .infra()
        .provider_client(materialized.channel_target.use_proxy())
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
    let mut request_lease =
        ApiKeyRequestLeaseFinalizer::new(request_lease, request_context.observation());

    let selected_provider_credential = target.selected_credential;
    let _ = request_context
        .observation()
        .attach_provider_credential(selected_provider_credential.key_id());
    let selected_provider_key_id = selected_provider_credential.key_id();
    let provider_credential = match materialize_selected_provider_credential(
        selected_provider_credential,
        materialized.channel_target.auth(),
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
        &materialized.channel_target,
        &provider_credential,
    ) {
        request_lease.release().await;
        return fail_before_send(&app_state, evidence_context, error).await;
    }
    apply_gateway_request_identity(&mut materialized.final_headers, &request_context);

    evidence_context.request_url = Some(materialized.final_url.clone());

    let billing_scene = cyder_domain::model::BillingScene::for_operation(operation)
        .expect("executable R10.2 operations always have one billing scene");
    let Some(primary_profile) = target.model.billing_profile(billing_scene).cloned() else {
        request_lease.release().await;
        return fail_before_send(
            &app_state,
            evidence_context,
            ProxyError::gateway(
                ProxyErrorCode::BillingServiceUnavailable,
                ExecutionStage::Governance,
                ResponseVisibility::NotVisible,
                None,
                "model billing profile is unavailable for the selected operation",
            ),
        )
        .await;
    };
    let primary_identity = match cyder_domain::usage::v2::UsageComponentIdentity::new(
        1,
        cyder_domain::usage::v2::UsageComponentRole::Primary,
        billing_scene,
        target.provider.id,
        target.model.id,
        target.model.version_id,
        target.model.model_name.clone(),
        target
            .model
            .real_model_name
            .clone()
            .unwrap_or_else(|| target.model.model_name.clone()),
    ) {
        Ok(identity) => identity,
        Err(_) => {
            request_lease.release().await;
            return fail_before_send(
                &app_state,
                evidence_context,
                ProxyError::gateway(
                    ProxyErrorCode::ServerError,
                    ExecutionStage::Governance,
                    ResponseVisibility::NotVisible,
                    None,
                    "selected model identity is invalid",
                ),
            )
            .await;
        }
    };
    let additional_components = match target.hosted_image_tool.as_ref() {
        Some(tool) => {
            let Some(profile) = tool
                .model
                .billing_profile(cyder_domain::model::BillingScene::HostedImageTool)
                .cloned()
            else {
                request_lease.release().await;
                return fail_before_send(
                    &app_state,
                    evidence_context,
                    ProxyError::gateway(
                        ProxyErrorCode::BillingServiceUnavailable,
                        ExecutionStage::Governance,
                        ResponseVisibility::NotVisible,
                        None,
                        "hosted image tool billing profile is unavailable",
                    ),
                )
                .await;
            };
            let identity = match cyder_domain::usage::v2::UsageComponentIdentity::new(
                2,
                cyder_domain::usage::v2::UsageComponentRole::HostedImageTool,
                cyder_domain::model::BillingScene::HostedImageTool,
                target.provider.id,
                tool.model.id,
                tool.model.version_id,
                tool.model.model_name.clone(),
                tool.model
                    .real_model_name
                    .clone()
                    .unwrap_or_else(|| tool.model.model_name.clone()),
            ) {
                Ok(identity) => identity,
                Err(_) => {
                    request_lease.release().await;
                    return fail_before_send(
                        &app_state,
                        evidence_context,
                        ProxyError::gateway(
                            ProxyErrorCode::ServerError,
                            ExecutionStage::Governance,
                            ResponseVisibility::NotVisible,
                            None,
                            "hosted image tool identity is invalid",
                        ),
                    )
                    .await;
                }
            };
            vec![(identity, profile)]
        }
        None => Vec::new(),
    };
    let components = std::iter::once((primary_identity, primary_profile))
        .chain(additional_components)
        .map(|(identity, profile)| {
            crate::service::rating_context::accounting::AccountingRatingDispatchTarget {
                profile: cyder_domain::cost::rating::v6::FrozenAccountingProfileV1 {
                    profile_id: profile.profile_id,
                    profile_version_id: profile.profile_version_id,
                    model_id: identity.model_id,
                    scene: identity.scene,
                    accounting_mode: profile.accounting_mode,
                    rate_card_id: profile.rate_card_id,
                },
                identity,
            }
        })
        .collect();
    let billing_target = crate::service::billing_context::accounting::AccountingDispatchTarget {
        request_id: evidence_context.request_id.as_str().to_owned(),
        api_key_id: api_key.id,
        components,
        known_price_facts: materialized.known_price_facts.clone(),
    };

    match send_materialized_request(
        Arc::clone(&app_state),
        cancellation,
        evidence_context,
        materialized.final_url,
        materialized.final_body,
        materialized.final_headers,
        public_model_identity,
        materialized.channel_target.use_proxy(),
        request_lease,
        materialized.response_mode,
        materialized.usage_profile,
        target.frozen_channel_api.api(),
        billing_target,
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
mod tests;
