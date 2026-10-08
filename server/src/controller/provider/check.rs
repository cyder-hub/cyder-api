use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension as AuditExtension;
use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, header::CONTENT_TYPE},
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    config::{NonStreamResponseConfig, ProxyTimeoutConfig},
    proxy::{
        ProxyCancellationContext, ProxyError, ProxyErrorCode, apply_request_patches,
        runtime::{
            request_patch::runtime_request_patch_trace_from_plan, transport::send_with_deadline,
        },
    },
    service::{
        admin::provider::{
            PrepareProviderCheckInput, ProviderCheckContext, ProviderCheckDraftChannel,
            ProviderCheckDraftModel,
        },
        app_state::AppState,
        channel_adapter::{
            ChannelRequestMode, ChannelRequestTarget, apply_channel_request_authentication,
            resolve_channel_request_target,
        },
        provider_credential::{
            ProviderCredential, ProviderCredentialError, resolve_draft_provider_credential,
            resolve_saved_provider_credential,
        },
        request_patch::resolve_request_patch_plan,
        secret_encryption::SensitiveSecret,
        upstream_response::{ResponseBodyReadTimeouts, read_complete_response_body_with_timeouts},
        vertex::invalidate_vertex_token,
    },
    utils::HttpResult,
};
use cyder_domain::channel::{ApiRequestContractId, ChannelApiIdentity};
use cyder_domain::model_diagnostics::{
    DiagnosticEntryKind, DiagnosticExecutionStatus, DiagnosticIntent,
};
use cyder_transform::validate_final_generation_request;

use super::{
    BootstrapProviderCommand, BootstrapProviderPayload, BootstrapProviderResponse, ManagerApiError,
    provider_json_payload,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftCheckModel {
    upstream_model_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftCheckChannel {
    channel_type: cyder_domain::channel::ChannelType,
    channel_config: cyder_domain::channel::ChannelConfig,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckProviderPayload {
    draft_channel: Option<DraftCheckChannel>,
    model_id: Option<i64>,
    draft_model: Option<DraftCheckModel>,
    provider_credential_id: Option<i64>,
    provider_credential: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ProviderCheckResult {
    pub success: bool,
    pub message: String,
    pub provider_id: i64,
    pub channel_api: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub provider_credential_id: Option<i64>,
}

impl ProviderCheckResult {
    fn success(context: &ProviderCheckContext, provider_credential_id: Option<i64>) -> Self {
        Self {
            success: true,
            message: "Provider check succeeded".to_string(),
            provider_id: context.provider.id,
            channel_api: context.channel_api,
            request_contract: context.request_contract,
            provider_credential_id,
        }
    }

    fn failed(
        context: &ProviderCheckContext,
        provider_credential_id: Option<i64>,
        message: String,
    ) -> Self {
        Self {
            success: false,
            message,
            provider_id: context.provider.id,
            channel_api: context.channel_api,
            request_contract: context.request_contract,
            provider_credential_id,
        }
    }
}

struct PreparedProviderCheckRequest {
    target: ChannelRequestTarget,
    final_url: Url,
    headers: HeaderMap,
    body: Value,
}

struct ProviderCheckExecutionError {
    response: ManagerApiError,
    result: cyder_domain::operation_audit::OperationResult,
}
impl From<ManagerApiError> for ProviderCheckExecutionError {
    fn from(response: ManagerApiError) -> Self {
        let result = temporary_check_failure(&response);
        Self { response, result }
    }
}
fn transport_failure(response: ManagerApiError) -> ProviderCheckExecutionError {
    ProviderCheckExecutionError {
        response,
        result: cyder_domain::operation_audit::OperationResult::TransportFailed,
    }
}

fn provider_check_patch_error(error: ProxyError) -> ManagerApiError {
    let formatted_error = error.to_string();
    match error.code() {
        ProxyErrorCode::InvalidRequestError
        | ProxyErrorCode::UpstreamInvalidRequestError
        | ProxyErrorCode::UnsupportedCapabilityError
        | ProxyErrorCode::RequestPatchConflictError => {
            ManagerApiError::ParamInvalid(Some(error.operator_message().to_string()))
        }
        _ => ManagerApiError::InternalServerError(Some(formatted_error)),
    }
}

fn provider_credential_error(error: ProviderCredentialError) -> ManagerApiError {
    match error {
        ProviderCredentialError::CredentialUnavailable => {
            ManagerApiError::ProviderApiKeySecretUnavailable
        }
        ProviderCredentialError::RuntimeStateUnavailable => {
            ManagerApiError::ProviderRuntimeRefreshFailed
        }
        ProviderCredentialError::NoEnabledCredential
        | ProviderCredentialError::VertexTokenUnavailable
        | ProviderCredentialError::ProxyRequiredButNotConfigured
        | ProviderCredentialError::UnsupportedProtocol
        | ProviderCredentialError::InvalidAuthHeader
        | ProviderCredentialError::DeadlineExceeded => {
            ManagerApiError::ParamInvalid(Some(error.to_string()))
        }
    }
}

fn check_body(contract: ApiRequestContractId, upstream_model: &str) -> Value {
    match contract {
        ApiRequestContractId::Responses => json!({
            "model": upstream_model,
            "input": "hi",
            "store": false,
            "stream": false,
            "max_output_tokens": 1
        }),
        ApiRequestContractId::ChatCompletions => json!({
            "model": upstream_model,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }),
        ApiRequestContractId::AnthropicMessages => json!({
            "model": upstream_model,
            "max_tokens": 1,
            "messages": [{"role": "user", "content": "hi"}],
            "stream": false
        }),
        ApiRequestContractId::GeminiGenerateContent => json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
            "generationConfig": {"candidateCount": 1, "maxOutputTokens": 1}
        }),
        ApiRequestContractId::ImagesGenerations
        | ApiRequestContractId::ImagesEdits
        | ApiRequestContractId::SiliconflowImages
        | ApiRequestContractId::OpenrouterImages
        | ApiRequestContractId::XaiImagesGenerations
        | ApiRequestContractId::XaiImagesEdits
        | ApiRequestContractId::GeminiCountTokens
        | ApiRequestContractId::OpenaiEmbeddings
        | ApiRequestContractId::CompatibleRerank => {
            unreachable!("a channel default generation API cannot use a Utility contract")
        }
    }
}

async fn prepare_provider_check_request(
    app_state: &Arc<AppState>,
    context: &ProviderCheckContext,
) -> Result<PreparedProviderCheckRequest, ManagerApiError> {
    let variants = app_state
        .catalog()
        .get_request_patch_variants()
        .await
        .map_err(|error| ManagerApiError::InternalServerError(Some(error.to_string())))?;
    let evaluation = resolve_request_patch_plan(
        variants.as_ref(),
        context.provider.id,
        context.provider.channel_type,
        context.request_contract,
        context.cache_model.as_ref().map(|model| model.id),
        None,
    );
    let trace = runtime_request_patch_trace_from_plan(&evaluation);
    if let Some(error) = trace.execution_error(
        &context.provider.provider_key,
        context
            .cache_model
            .as_ref()
            .map_or("<provider-check>", |model| model.model_name.as_str()),
    ) {
        return Err(provider_check_patch_error(error));
    }

    let target = resolve_channel_request_target(
        &context.provider.channel_config,
        context.channel_api,
        &context.upstream_model_name,
        ChannelRequestMode::NonStream,
    )
    .map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "Provider default generation API cannot be checked: {error}"
        )))
    })?;
    debug_assert_eq!(target.request_contract(), context.request_contract);
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let mut body = check_body(context.request_contract, &context.upstream_model_name);
    let mut final_url = target.url().clone();
    apply_request_patches(
        &mut body,
        &mut final_url,
        &mut headers,
        &trace.applied_rules,
    )
    .map_err(provider_check_patch_error)?;
    validate_final_generation_request(&body, target.upstream_protocol(), &context.channel_api)
        .map_err(|error| {
            ManagerApiError::ParamInvalid(Some(format!(
                "Provider check request is invalid at {}: {}",
                error.path, error.reason
            )))
        })?;
    Ok(PreparedProviderCheckRequest {
        target,
        final_url,
        headers,
        body,
    })
}

async fn send_provider_check_request(
    app_state: &Arc<AppState>,
    credential: &ProviderCredential,
    mut prepared: PreparedProviderCheckRequest,
    proxy_timeouts: &ProxyTimeoutConfig,
    response_limits: &NonStreamResponseConfig,
) -> Result<(), ProviderCheckExecutionError> {
    apply_channel_request_authentication(&mut prepared.headers, &prepared.target, credential)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    let client = app_state
        .infra()
        .provider_client(prepared.target.use_proxy())
        .await
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    let cancellation = ProxyCancellationContext::new();
    let response = send_with_deadline(
        &cancellation,
        client
            .request(prepared.target.method().clone(), prepared.final_url)
            .headers(prepared.headers)
            .json(&prepared.body),
        "Provider check request",
        proxy_timeouts,
    )
    .await
    .map_err(|error| {
        transport_failure(ManagerApiError::ParamInvalid(Some(
            error.public_message().to_string(),
        )))
    })?;
    if !response.status().is_success() {
        return Err(transport_failure(ManagerApiError::ParamInvalid(Some(
            format!(
                "Provider default generation API returned status {}",
                response.status()
            ),
        ))));
    }
    let body = read_complete_response_body_with_timeouts(
        response,
        response_limits,
        Some(ResponseBodyReadTimeouts {
            first_byte: proxy_timeouts.first_byte(),
            response_idle: proxy_timeouts.response_idle(),
        }),
        |_, _, _| {},
    )
    .await
    .map_err(|error| {
        transport_failure(ManagerApiError::ParamInvalid(Some(format!(
            "Provider check response could not be read: {error}"
        ))))
    })?;
    if matches!(
        prepared.target.identity().channel_type,
        cyder_domain::channel::ChannelType::Deepseek
            | cyder_domain::channel::ChannelType::Clinepass
    ) {
        let downstream = match prepared.target.upstream_protocol() {
            cyder_domain::enums::UpstreamProtocol::Openai => {
                cyder_domain::enums::DownstreamProtocol::Openai
            }
            cyder_domain::enums::UpstreamProtocol::Responses => {
                cyder_domain::enums::DownstreamProtocol::Responses
            }
            cyder_domain::enums::UpstreamProtocol::Anthropic => {
                cyder_domain::enums::DownstreamProtocol::Anthropic
            }
            cyder_domain::enums::UpstreamProtocol::Gemini => {
                cyder_domain::enums::DownstreamProtocol::Gemini
            }
        };
        let output = cyder_transform::transform_result_for_channel_api_bytes(
            app_state.transform_context(),
            &body.bytes,
            &prepared.target.identity(),
            downstream,
            None,
        )
        .map_err(|failure| {
            transport_failure(ManagerApiError::ParamInvalid(Some(format!(
                "Provider check response failed channel validation: {:?}",
                failure.reason_code,
            ))))
        })?;
        if output.value.application_outcome != cyder_transform::ResponseApplicationOutcome::Success
        {
            return Err(transport_failure(ManagerApiError::ParamInvalid(Some(
                "Provider check returned a failed application response".into(),
            ))));
        }
    }
    Ok(())
}

async fn execute_provider_check(
    app_state: &Arc<AppState>,
    context: &ProviderCheckContext,
) -> Result<ProviderCheckResult, ProviderCheckExecutionError> {
    let prepared = prepare_provider_check_request(app_state, context).await?;
    let (credential, transient_key_id) = match (
        context.provider_credential_id,
        context.provider_credential.as_ref(),
    ) {
        (Some(key_id), None) => (
            resolve_saved_provider_credential(
                context.provider.id,
                key_id,
                prepared.target.use_proxy(),
                prepared.target.auth(),
                app_state,
            )
            .await
            .map_err(provider_credential_error)?,
            None,
        ),
        (None, Some(secret)) => {
            let key_id = crate::service::id_generator::generate_id();
            (
                resolve_draft_provider_credential(
                    key_id,
                    SensitiveSecret::new(secret.clone()),
                    prepared.target.use_proxy(),
                    prepared.target.auth(),
                    app_state,
                )
                .await
                .map_err(provider_credential_error)?,
                Some(key_id),
            )
        }
        _ => {
            return Err(ManagerApiError::ParamInvalid(Some(
                "Exactly one of provider_credential_id or provider_credential must be provided"
                    .to_string(),
            ))
            .into());
        }
    };
    let credential_id = context.provider_credential_id;
    let proxy_request_config = app_state.infra().proxy_request_config();
    let result = send_provider_check_request(
        app_state,
        &credential,
        prepared,
        &proxy_request_config.timeouts,
        &proxy_request_config.non_stream_response,
    )
    .await;
    if let Some(key_id) = transient_key_id {
        invalidate_vertex_token(key_id);
    }
    result?;
    crate::info_event!(
        "manager.provider_check_succeeded",
        provider_id = context.provider.id,
        channel_type = format!("{:?}", context.provider.channel_type),
        channel_api_id = format!("{:?}", context.channel_api.api_id),
        provider_credential_id = credential_id,
    );
    Ok(ProviderCheckResult::success(context, credential_id))
}

#[cfg(test)]
pub(super) async fn check_provider(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    payload: Result<Json<CheckProviderPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderCheckResult>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
    let context = prepare_check_payload(&app_state, provider_id, payload).await?;
    Ok(HttpResult::new(
        execute_provider_check(&app_state, &context)
            .await
            .map_err(|error| error.response)?,
    ))
}

async fn prepare_check_payload(
    app_state: &Arc<AppState>,
    provider_id: i64,
    payload: CheckProviderPayload,
) -> Result<ProviderCheckContext, ManagerApiError> {
    let context = app_state
        .admin()
        .provider
        .prepare_provider_check(
            provider_id,
            PrepareProviderCheckInput {
                draft_channel: payload
                    .draft_channel
                    .map(|draft| ProviderCheckDraftChannel {
                        channel_type: draft.channel_type,
                        channel_config: draft.channel_config,
                    }),
                model_id: payload.model_id,
                draft_model: payload.draft_model.map(|draft| ProviderCheckDraftModel {
                    upstream_model_name: draft.upstream_model_name,
                }),
                provider_credential_id: payload.provider_credential_id,
                provider_credential: payload.provider_credential,
            },
        )
        .await?;
    Ok(context)
}

async fn execute_check_payload_audited(
    app_state: Arc<AppState>,
    actor: &VerifiedOperationActor,
    provider_id: i64,
    payload: CheckProviderPayload,
) -> Result<HttpResult<ProviderCheckResult>, ManagerApiError> {
    let context = prepare_check_payload(&app_state, provider_id, payload).await?;
    app_state
        .admin()
        .provider
        .run_connection_check(
            actor,
            context.provider.id,
            execute_provider_check(&app_state, &context),
            |result| result.success,
            |error| error.result,
        )
        .await
        .map_err(|_| ManagerApiError::StoreError(None))?
        .map_err(|error| error.response)
        .map(HttpResult::new)
}

fn temporary_check_failure(
    error: &ManagerApiError,
) -> cyder_domain::operation_audit::OperationResult {
    use cyder_domain::operation_audit::OperationResult;
    match error {
        ManagerApiError::ParamInvalid(_) | ManagerApiError::ProviderApiKeySecretUnavailable => {
            OperationResult::InvalidInput
        }
        ManagerApiError::DatabaseDup(_) => OperationResult::Conflict,
        ManagerApiError::NotFound(_) => OperationResult::NotFound,
        ManagerApiError::StoreError(_)
        | ManagerApiError::DatabaseFatal(_)
        | ManagerApiError::InternalServerError(_) => OperationResult::StorageUnavailable,
        _ => OperationResult::TransportFailed,
    }
}

pub(super) async fn check_provider_route(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(provider_id): Path<i64>,
    Extension(manager): Extension<crate::utils::auth::ManagerAuthContext>,
    payload: Result<Json<CheckProviderPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderCheckResult>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
    let is_saved_only = payload.draft_channel.is_none()
        && payload.draft_model.is_none()
        && payload.provider_credential.is_none()
        && payload.model_id.is_some()
        && payload.provider_credential_id.is_some();
    if !is_saved_only {
        return execute_check_payload_audited(app_state, &actor, provider_id, payload).await;
    }
    let model_id = payload.model_id.expect("saved-only check has a model");
    let provider_credential_id = payload
        .provider_credential_id
        .expect("saved-only check has a credential");
    let preview_input = crate::service::model_diagnostics::planner::DiagnosticPlanInput {
        manager_id: manager.manager_id,
        provider_id,
        intent: DiagnosticIntent::Preview,
        entry_kind: DiagnosticEntryKind::ModelQuick,
        model_id: Some(model_id),
        provider_credential_id: Some(provider_credential_id),
        reference_model_id: None,
        host_model_id: None,
        api_ids: Vec::new(),
        case_ids: Vec::new(),
        api_case_selections: Vec::new(),
        preview_fingerprint: None,
    };
    let preview = crate::service::model_diagnostics::planner::build_plan(&app_state, preview_input)
        .await
        .map_err(super::super::model_diagnostics::plan_error)?;
    let prepared = crate::service::model_diagnostics::planner::build_plan(
        &app_state,
        crate::service::model_diagnostics::planner::DiagnosticPlanInput {
            manager_id: manager.manager_id,
            provider_id,
            intent: DiagnosticIntent::Prepare,
            entry_kind: DiagnosticEntryKind::ModelQuick,
            model_id: Some(model_id),
            provider_credential_id: Some(provider_credential_id),
            reference_model_id: None,
            host_model_id: None,
            api_ids: Vec::new(),
            case_ids: Vec::new(),
            api_case_selections: Vec::new(),
            preview_fingerprint: Some(preview.fingerprint),
        },
    )
    .await
    .map_err(super::super::model_diagnostics::plan_error)?;
    let item = prepared
        .items
        .into_iter()
        .find(|item| item.executable)
        .ok_or_else(|| ManagerApiError::ParamInvalid(Some("no executable quick check".into())))?;
    let token = item
        .execution_credential
        .ok_or_else(|| ManagerApiError::InternalServerError(None))?;
    let credential = app_state
        .model_diagnostics()
        .authority()
        .verify(&token, manager.manager_id, chrono::Utc::now().timestamp())
        .map_err(|error| ManagerApiError::DiagnosticCredentialInvalid {
            reason: error.to_string(),
        })?;
    let _permit = app_state
        .model_diagnostics()
        .authority()
        .try_acquire()
        .ok_or(ManagerApiError::DiagnosticBusy)?;
    let result = crate::proxy::model_diagnostics::runner::execute_prepared_case_audited(
        Arc::clone(&app_state),
        &actor,
        crate::proxy::model_diagnostics::runner::DiagnosticAuditCommand::SavedProviderCheck,
        credential,
        crate::proxy::model_diagnostics::execution::DiagnosticRequestCancellation::new(),
    )
    .await
    .map_err(|_| ManagerApiError::StoreError(None))?;
    let success = result.status == DiagnosticExecutionStatus::Succeeded;
    Ok(HttpResult::new(ProviderCheckResult {
        success,
        message: result
            .error
            .unwrap_or_else(|| "Provider check succeeded".to_string()),
        provider_id,
        channel_api: item.api,
        request_contract: item
            .api
            .definition()
            .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?
            .request_contract,
        provider_credential_id: Some(provider_credential_id),
    }))
}

fn base_error_message(error: &ManagerApiError) -> String {
    match error {
        ManagerApiError::ParamInvalid(message)
        | ManagerApiError::DatabaseFatal(message)
        | ManagerApiError::DatabaseDup(message)
        | ManagerApiError::NotFound(message)
        | ManagerApiError::Unauthorized(message)
        | ManagerApiError::Forbidden(message)
        | ManagerApiError::StoreError(message)
        | ManagerApiError::InternalServerError(message) => message
            .clone()
            .unwrap_or_else(|| "Provider check failed".to_string()),
        _ => "Provider check failed".to_string(),
    }
}

pub(super) async fn bootstrap_provider(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    payload: Result<Json<BootstrapProviderPayload>, JsonRejection>,
) -> Result<HttpResult<BootstrapProviderResponse>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
    let provider_id = crate::service::id_generator::generate_id();
    let created = app_state
        .admin()
        .provider
        .bootstrap_provider_persist_audited(
            &actor,
            BootstrapProviderCommand {
                provider_id,
                provider_key: payload.provider_key,
                name: payload.name,
                channel_type: payload.channel_type,
                channel_config: payload.channel_config,
                credential_selection_mode: payload.credential_selection_mode,
                credential: payload.credential,
                credential_description: payload.credential_description,
            },
        )
        .await?;

    let check_result: Option<ProviderCheckResult> = None;
    app_state
        .admin()
        .provider
        .record_bootstrap_event(&created, check_result.as_ref().map(|result| result.success))
        .await;
    Ok(HttpResult::new(BootstrapProviderResponse {
        persisted: created,
        check_result,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::channel::{
        ChannelConfig, ChannelType, DeploymentRootConfig, GenerationApiPolicy, KnownApiRootConfig,
    };

    #[test]
    fn provider_check_result_keeps_channel_identity() {
        let identity = cyder_domain::channel::ChannelApiIdentity {
            channel_type: cyder_domain::channel::ChannelType::Openai,
            api_id: cyder_domain::channel::ChannelApiId::Responses,
        };
        let result = ProviderCheckResult {
            success: true,
            message: "ok".into(),
            provider_id: 1,
            channel_api: identity,
            request_contract: ApiRequestContractId::Responses,
            provider_credential_id: Some(2),
        };
        assert_eq!(result.channel_api, identity);
    }

    #[test]
    fn new_channel_checks_use_the_default_non_stream_conversation_without_a_probe() {
        let cases = [
            (
                ChannelType::Cliproxyapi,
                ChannelConfig::Cliproxyapi(DeploymentRootConfig {
                    base_url: "https://cli.example/deployment".into(),
                    use_proxy: false,
                    generation_api_policy: GenerationApiPolicy::initial(ChannelType::Cliproxyapi),
                }),
                "/deployment/v1/chat/completions",
            ),
            (
                ChannelType::Siliconflow,
                ChannelConfig::Siliconflow(KnownApiRootConfig::for_channel(
                    ChannelType::Siliconflow,
                )),
                "/v1/chat/completions",
            ),
        ];

        for (channel_type, config, expected_path) in cases {
            let definition = channel_type.definition();
            let default_api = definition
                .api(config.generation_api_policy().default_api())
                .unwrap();
            assert!(
                default_api
                    .implements_operation(cyder_domain::enums::RequestOperation::Conversation)
            );
            let identity = ChannelApiIdentity {
                channel_type,
                api_id: default_api.id,
            };
            let target = resolve_channel_request_target(
                &config,
                identity,
                "test-model",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(target.url().path(), expected_path);
            assert_eq!(target.url().query(), None);
            let body = check_body(default_api.request_contract, "test-model");
            assert_eq!(body["stream"], false);
            assert_eq!(body["model"], "test-model");
        }
    }
}
