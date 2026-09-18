use std::sync::Arc;

use axum::{
    Json,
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
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity},
    enums::ModelKind,
};
use cyder_transform::validate_final_generation_request;

use super::{
    BootstrapProviderCommand, BootstrapProviderPayload, BootstrapProviderResponse, ManagerApiError,
    provider_json_payload,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftCheckModel {
    model_kind: ModelKind,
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
        ApiRequestContractId::GeminiCountTokens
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
) -> Result<(), ManagerApiError> {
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
    .map_err(|error| ManagerApiError::ParamInvalid(Some(error.public_message().to_string())))?;
    if !response.status().is_success() {
        return Err(ManagerApiError::ParamInvalid(Some(format!(
            "Provider default generation API returned status {}",
            response.status()
        ))));
    }
    read_complete_response_body_with_timeouts(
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
        ManagerApiError::ParamInvalid(Some(format!(
            "Provider check response could not be read: {error}"
        )))
    })?;
    Ok(())
}

async fn execute_provider_check(
    app_state: &Arc<AppState>,
    context: &ProviderCheckContext,
) -> Result<ProviderCheckResult, ManagerApiError> {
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
            )));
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

pub(super) async fn check_provider(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    payload: Result<Json<CheckProviderPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderCheckResult>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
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
                    model_kind: draft.model_kind,
                    upstream_model_name: draft.upstream_model_name,
                }),
                provider_credential_id: payload.provider_credential_id,
                provider_credential: payload.provider_credential,
            },
        )
        .await?;
    Ok(HttpResult::new(
        execute_provider_check(&app_state, &context).await?,
    ))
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
    payload: Result<Json<BootstrapProviderPayload>, JsonRejection>,
) -> Result<HttpResult<BootstrapProviderResponse>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
    let provider_id = crate::service::id_generator::generate_id();
    let perform_check = payload.perform_check;
    let created = app_state
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: payload.provider_key,
            name: payload.name,
            channel_type: payload.channel_type,
            channel_config: payload.channel_config,
            credential_selection_mode: payload.credential_selection_mode,
            credential: payload.credential,
            credential_description: payload.credential_description,
            model_name: payload.model_name,
            real_model_name: payload.real_model_name,
            model_kind: payload.model_kind,
            billing_mode: payload.billing_mode,
        })
        .await?;

    let check_result = if !perform_check || created.created_model.model_kind != ModelKind::Chat {
        None
    } else {
        let context = app_state
            .admin()
            .provider
            .prepare_provider_check(
                created.provider.id,
                PrepareProviderCheckInput {
                    draft_channel: None,
                    model_id: Some(created.created_model.id),
                    draft_model: None,
                    provider_credential_id: Some(created.created_credential.id),
                    provider_credential: None,
                },
            )
            .await?;
        match execute_provider_check(&app_state, &context).await {
            Ok(result) => Some(result),
            Err(error) => Some(ProviderCheckResult::failed(
                &context,
                Some(created.created_credential.id),
                base_error_message(&error),
            )),
        }
    };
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
        ChannelApiId, ChannelConfig, ChannelType, CompatibleApiRootConfig, KnownApiRootConfig,
        VertexChannelConfig,
    };

    fn config(channel_type: ChannelType) -> ChannelConfig {
        let known = || KnownApiRootConfig {
            base_url_override: Some("https://provider.example/v1".to_string()),
            use_proxy: false,
        };
        let compatible = || CompatibleApiRootConfig {
            base_url: "https://compatible.example/v1".to_string(),
            use_proxy: false,
        };
        match channel_type {
            ChannelType::Openai => ChannelConfig::Openai(known()),
            ChannelType::Anthropic => ChannelConfig::Anthropic(known()),
            ChannelType::Gemini => ChannelConfig::Gemini(known()),
            ChannelType::VertexAi => ChannelConfig::VertexAi(VertexChannelConfig {
                project: "project-a".to_string(),
                location: "global".to_string(),
                use_proxy: false,
            }),
            ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(compatible()),
            ChannelType::ResponsesCompatible => ChannelConfig::ResponsesCompatible(compatible()),
            ChannelType::AnthropicCompatible => ChannelConfig::AnthropicCompatible(compatible()),
            ChannelType::GeminiCompatible => ChannelConfig::GeminiCompatible(compatible()),
        }
    }

    #[test]
    fn every_channel_check_uses_exactly_its_code_owned_default_generation_api() {
        for channel_type in ChannelType::ALL {
            let api = channel_type.definition().default_generation_api().unwrap();
            let identity = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            let target = resolve_channel_request_target(
                &config(channel_type),
                identity,
                "model-a",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            let body = check_body(api.request_contract, "model-a");
            validate_final_generation_request(&body, target.upstream_protocol(), &identity)
                .unwrap();
            assert_eq!(target.identity(), identity);
            assert_eq!(target.request_contract(), api.request_contract);
        }
        assert_eq!(
            ChannelType::Openai
                .definition()
                .default_generation_api()
                .unwrap()
                .id,
            ChannelApiId::Responses
        );
        assert_eq!(
            ChannelType::Gemini
                .definition()
                .default_generation_api()
                .unwrap()
                .id,
            ChannelApiId::GenerateContent
        );
    }

    #[test]
    fn check_payload_requires_one_model_and_one_credential_at_service_boundary() {
        let payload = serde_json::from_value::<CheckProviderPayload>(serde_json::json!({
            "model_id": 1,
            "draft_model": null,
            "provider_credential_id": 2,
            "provider_credential": null
        }))
        .unwrap();
        assert_eq!(payload.model_id, Some(1));
        assert_eq!(payload.provider_credential_id, Some(2));

        let retired = serde_json::from_value::<CheckProviderPayload>(serde_json::json!({
            "model_id": 1,
            "provider_credential_id": 2,
            "source_id": 3
        }))
        .unwrap_err();
        assert!(retired.to_string().contains("unknown field"));
    }
}
