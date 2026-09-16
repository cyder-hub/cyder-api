use crate::config::{NonStreamResponseConfig, ProxyTimeoutConfig};
use crate::proxy::runtime::{
    request_patch::runtime_request_patch_trace_from_plan, transport::send_with_deadline,
};
use crate::proxy::{ProxyCancellationContext, ProxyError, ProxyErrorCode, apply_request_patches};
use crate::service::admin::model::{
    ModelBillingReadiness, ModelDetail, ModelRateCardSummary, ModelSourceConfigSummary,
};
use crate::service::admin::provider::{
    BootstrapProviderCommand, CreateProviderCredentialInput, PrepareProviderCheckInput,
    ProviderAdminDetail, ProviderCheckDraftModel, ProviderCredentialReveal,
    ProviderModelAdminDetail, ProviderUpdateInput, ProviderUpsertInput, SourceImpactAction,
    SourceImpactReport, UpdateProviderCredentialInput, UpstreamSourceCreateInput,
    UpstreamSourceUpdateInput,
};
use crate::service::app_state::{AppState, StateRouter, create_state_router}; // Added AppState
use crate::service::request_patch::resolve_request_patch_plan;
use axum::{
    Extension,
    extract::{Json, Path, State, rejection::JsonRejection}, // Added State
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use cyder_database::{
    provider::BootstrapProviderResult, request_patch::RequestPatchVariantAggregate,
};
use cyder_domain::logical_model::LogicalPublicNameImpactFingerprint;
use cyder_domain::model::Model;
use cyder_domain::provider::balance::ProviderBalanceQueryConfig;
use cyder_domain::provider::{
    ProviderAggregate, ProviderCredentialSummary, ProviderSummaryItem, UpstreamSource,
};
use cyder_domain::request_patch::RuntimeResolvedRequestPatch;
use reqwest::{
    StatusCode, Url,
    header::{CONTENT_TYPE, HeaderMap, HeaderValue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::utils::{HttpResult, auth::ManagerAuthContext};

use super::{ManagerApiError, auth::authorize_secret_governance_command};
use crate::service::cache::types::CacheModel;
use crate::service::provider_credential::{
    ProviderCredential, ProviderCredentialError, apply_provider_request_auth_header,
    resolve_draft_provider_credential, resolve_saved_provider_credential,
    upstream_protocol_for_profile,
};
use crate::service::provider_http::{
    GeminiModelOperation, anthropic_messages_url, base_url_is_default,
    enforce_anthropic_version_header, gemini_operation_target_url, gemini_source_check_body,
    join_base_url_and_operation_path, normalize_provider_base_url, normalize_source_base_url,
    sanitize_gemini_request_headers, validate_gemini_pre_auth_target,
    validate_gemini_source_check_response,
};
use crate::service::secret_encryption::SensitiveSecret;
use crate::service::upstream_profile::{UpstreamOperation, resolve_source_operation_url};
use crate::service::upstream_response::{
    ResponseBodyReadTimeouts, apply_upstream_accept_encoding, normalize_content_type,
    read_complete_response_body_with_timeouts,
};
use cyder_domain::enums::{
    BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile, UpstreamProfileType,
    UpstreamProtocol,
};
use cyder_transform::{finalize_request_data, validate_final_generation_request};

mod balance;

#[derive(Serialize)]
struct ProviderModelDetailResponse {
    #[serde(flatten)]
    detail: ModelDetail,
    source_config: ModelSourceConfigSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

impl From<ProviderModelAdminDetail> for ProviderModelDetailResponse {
    fn from(detail: ProviderModelAdminDetail) -> Self {
        Self {
            detail: detail.detail,
            source_config: detail.source_config,
            rate_card: detail.rate_card,
            billing_readiness: detail.billing_readiness,
        }
    }
}

#[derive(Serialize)]
struct SourceCommonResponse {
    id: i64,
    provider_id: i64,
    base_url: String,
    base_url_is_default: bool,
    reported_cost_profile: ReportedCostProfile,
    use_proxy: bool,
    is_enabled: bool,
    is_default: bool,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Serialize)]
#[serde(tag = "profile_type")]
enum UpstreamSourceResponse {
    #[serde(rename = "OPENAI")]
    Openai {
        #[serde(flatten)]
        common: SourceCommonResponse,
        chat_completions_enabled: bool,
        chat_completions_path_override: Option<String>,
        embeddings_enabled: bool,
        embeddings_path_override: Option<String>,
    },
    #[serde(rename = "OPENAI_COMPATIBLE")]
    OpenaiCompatible {
        #[serde(flatten)]
        common: SourceCommonResponse,
        chat_completions_enabled: bool,
        chat_completions_path_override: Option<String>,
        embeddings_enabled: bool,
        embeddings_path_override: Option<String>,
        rerank_enabled: bool,
        rerank_path_override: Option<String>,
    },
    #[serde(rename = "GEMINI_OPENAI")]
    GeminiOpenai {
        #[serde(flatten)]
        common: SourceCommonResponse,
        chat_completions_enabled: bool,
        chat_completions_path_override: Option<String>,
        embeddings_enabled: bool,
        embeddings_path_override: Option<String>,
    },
    #[serde(rename = "GEMINI")]
    Gemini {
        #[serde(flatten)]
        common: SourceCommonResponse,
    },
    #[serde(rename = "VERTEX")]
    Vertex {
        #[serde(flatten)]
        common: SourceCommonResponse,
    },
    #[serde(rename = "ANTHROPIC")]
    Anthropic {
        #[serde(flatten)]
        common: SourceCommonResponse,
    },
    #[serde(rename = "RESPONSES")]
    Responses {
        #[serde(flatten)]
        common: SourceCommonResponse,
    },
}

impl From<UpstreamSource> for UpstreamSourceResponse {
    fn from(source: UpstreamSource) -> Self {
        let common = SourceCommonResponse {
            id: source.id,
            provider_id: source.provider_id,
            base_url: source.base_url.clone(),
            base_url_is_default: base_url_is_default(&source.profile_type, &source.base_url),
            reported_cost_profile: source.reported_cost_profile,
            use_proxy: source.use_proxy,
            is_enabled: source.is_enabled,
            is_default: source.is_default,
            deleted_at: source.deleted_at,
            created_at: source.created_at,
            updated_at: source.updated_at,
        };
        match source.profile_type {
            UpstreamProfileType::Openai => Self::Openai {
                common,
                chat_completions_enabled: source.chat_completions_enabled.unwrap_or(false),
                chat_completions_path_override: source.chat_completions_path_override,
                embeddings_enabled: source.embeddings_enabled.unwrap_or(false),
                embeddings_path_override: source.embeddings_path_override,
            },
            UpstreamProfileType::OpenaiCompatible => Self::OpenaiCompatible {
                common,
                chat_completions_enabled: source.chat_completions_enabled.unwrap_or(false),
                chat_completions_path_override: source.chat_completions_path_override,
                embeddings_enabled: source.embeddings_enabled.unwrap_or(false),
                embeddings_path_override: source.embeddings_path_override,
                rerank_enabled: source.rerank_enabled.unwrap_or(false),
                rerank_path_override: source.rerank_path_override,
            },
            UpstreamProfileType::GeminiOpenai => Self::GeminiOpenai {
                common,
                chat_completions_enabled: source.chat_completions_enabled.unwrap_or(false),
                chat_completions_path_override: source.chat_completions_path_override,
                embeddings_enabled: source.embeddings_enabled.unwrap_or(false),
                embeddings_path_override: source.embeddings_path_override,
            },
            UpstreamProfileType::Gemini => Self::Gemini { common },
            UpstreamProfileType::Vertex => Self::Vertex { common },
            UpstreamProfileType::Anthropic => Self::Anthropic { common },
            UpstreamProfileType::Responses => Self::Responses { common },
        }
    }
}

#[derive(Serialize)]
struct ProviderAggregateResponse {
    #[serde(flatten)]
    provider: cyder_domain::provider::Provider,
    upstream_sources: Vec<UpstreamSourceResponse>,
}

impl From<ProviderAggregate> for ProviderAggregateResponse {
    fn from(aggregate: ProviderAggregate) -> Self {
        Self {
            provider: aggregate.provider,
            upstream_sources: aggregate
                .upstream_sources
                .into_iter()
                .map(UpstreamSourceResponse::from)
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct ProviderDetailResponse {
    provider: ProviderAggregateResponse,
    models: Vec<ProviderModelDetailResponse>,
    provider_credentials: Vec<ProviderCredentialSummary>,
    request_patch_variants: Vec<RequestPatchVariantAggregate>,
}

impl From<ProviderAdminDetail> for ProviderDetailResponse {
    fn from(detail: ProviderAdminDetail) -> Self {
        Self {
            provider: detail.provider.into(),
            models: detail.models.into_iter().map(Into::into).collect(),
            provider_credentials: detail.provider_keys,
            request_patch_variants: detail.request_patch_variants,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceLifecyclePayload {
    #[serde(default)]
    reported_cost_profile: ReportedCostProfile,
    #[serde(default)]
    use_proxy: bool,
    #[serde(default = "default_enabled")]
    is_enabled: bool,
    #[serde(default)]
    is_default: bool,
}

fn default_enabled() -> bool {
    true
}

fn provider_json_payload<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|_| ManagerApiError::ParamInvalid(Some("invalid JSON body".to_string())))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenAiSourcePayload {
    base_url: Option<String>,
    #[serde(flatten)]
    lifecycle: SourceLifecyclePayload,
    chat_completions_enabled: Option<bool>,
    chat_completions_path_override: Option<String>,
    embeddings_enabled: Option<bool>,
    embeddings_path_override: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenAiCompatibleSourcePayload {
    base_url: String,
    #[serde(flatten)]
    lifecycle: SourceLifecyclePayload,
    chat_completions_enabled: Option<bool>,
    chat_completions_path_override: Option<String>,
    embeddings_enabled: Option<bool>,
    embeddings_path_override: Option<String>,
    rerank_enabled: Option<bool>,
    rerank_path_override: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeSourcePayload {
    base_url: String,
    #[serde(flatten)]
    lifecycle: SourceLifecyclePayload,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "profile_type")]
enum UpstreamSourcePayload {
    #[serde(rename = "OPENAI")]
    Openai(OpenAiSourcePayload),
    #[serde(rename = "OPENAI_COMPATIBLE")]
    OpenaiCompatible(OpenAiCompatibleSourcePayload),
    #[serde(rename = "GEMINI_OPENAI")]
    GeminiOpenai(OpenAiSourcePayload),
    #[serde(rename = "GEMINI")]
    Gemini(NativeSourcePayload),
    #[serde(rename = "VERTEX")]
    Vertex(NativeSourcePayload),
    #[serde(rename = "ANTHROPIC")]
    Anthropic(NativeSourcePayload),
    #[serde(rename = "RESPONSES")]
    Responses(NativeSourcePayload),
}

impl UpstreamSourcePayload {
    fn into_input(self) -> UpstreamSourceCreateInput {
        match self {
            Self::Openai(payload) => openai_source_input(UpstreamProfileType::Openai, payload),
            Self::GeminiOpenai(payload) => {
                openai_source_input(UpstreamProfileType::GeminiOpenai, payload)
            }
            Self::OpenaiCompatible(payload) => UpstreamSourceCreateInput {
                profile_type: UpstreamProfileType::OpenaiCompatible,
                reported_cost_profile: payload.lifecycle.reported_cost_profile,
                base_url: Some(payload.base_url),
                use_proxy: payload.lifecycle.use_proxy,
                chat_completions_enabled: payload.chat_completions_enabled,
                chat_completions_path_override: payload.chat_completions_path_override,
                embeddings_enabled: payload.embeddings_enabled,
                embeddings_path_override: payload.embeddings_path_override,
                rerank_enabled: payload.rerank_enabled,
                rerank_path_override: payload.rerank_path_override,
                is_enabled: payload.lifecycle.is_enabled,
                is_default: payload.lifecycle.is_default,
            },
            Self::Gemini(payload) => native_source_input(UpstreamProfileType::Gemini, payload),
            Self::Vertex(payload) => native_source_input(UpstreamProfileType::Vertex, payload),
            Self::Anthropic(payload) => {
                native_source_input(UpstreamProfileType::Anthropic, payload)
            }
            Self::Responses(payload) => {
                native_source_input(UpstreamProfileType::Responses, payload)
            }
        }
    }
}

fn openai_source_input(
    profile_type: UpstreamProfileType,
    payload: OpenAiSourcePayload,
) -> UpstreamSourceCreateInput {
    UpstreamSourceCreateInput {
        profile_type,
        reported_cost_profile: payload.lifecycle.reported_cost_profile,
        base_url: payload.base_url,
        use_proxy: payload.lifecycle.use_proxy,
        chat_completions_enabled: payload.chat_completions_enabled,
        chat_completions_path_override: payload.chat_completions_path_override,
        embeddings_enabled: payload.embeddings_enabled,
        embeddings_path_override: payload.embeddings_path_override,
        rerank_enabled: None,
        rerank_path_override: None,
        is_enabled: payload.lifecycle.is_enabled,
        is_default: payload.lifecycle.is_default,
    }
}

fn native_source_input(
    profile_type: UpstreamProfileType,
    payload: NativeSourcePayload,
) -> UpstreamSourceCreateInput {
    UpstreamSourceCreateInput {
        profile_type,
        reported_cost_profile: payload.lifecycle.reported_cost_profile,
        base_url: Some(payload.base_url),
        use_proxy: payload.lifecycle.use_proxy,
        chat_completions_enabled: None,
        chat_completions_path_override: None,
        embeddings_enabled: None,
        embeddings_path_override: None,
        rerank_enabled: None,
        rerank_path_override: None,
        is_enabled: payload.lifecycle.is_enabled,
        is_default: payload.lifecycle.is_default,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BootstrapProviderPayload {
    initial_source: UpstreamSourcePayload,
    credential_secret: String,
    public_name: String,
    name: Option<String>,
    key: Option<String>,
    upstream_model_name: Option<String>,
    model_kind: ModelKind,
    billing_mode: BillingMode,
    #[serde(default)]
    save_and_test: bool,
    credential_description: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum BootstrapCheckStatus {
    Success,
    Failed,
    CheckSkipped,
}

#[derive(Serialize)]
struct BootstrapCheckResult {
    status: BootstrapCheckStatus,
    message: String,
}

impl BootstrapCheckResult {
    fn success(message: impl Into<String>) -> Self {
        Self {
            status: BootstrapCheckStatus::Success,
            message: message.into(),
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            status: BootstrapCheckStatus::Failed,
            message: message.into(),
        }
    }

    fn skipped(message: impl Into<String>) -> Self {
        Self {
            status: BootstrapCheckStatus::CheckSkipped,
            message: message.into(),
        }
    }

    fn event_success(&self) -> Option<bool> {
        match self.status {
            BootstrapCheckStatus::Success => Some(true),
            BootstrapCheckStatus::Failed => Some(false),
            BootstrapCheckStatus::CheckSkipped => None,
        }
    }
}

#[derive(Serialize)]
struct BootstrapProviderResponse {
    provider: ProviderAggregateResponse,
    created_credential: ProviderCredentialSummary,
    created_model: Model,
    provider_name: String,
    provider_key: String,
    check_result: Option<BootstrapCheckResult>,
}

async fn list(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ProviderAggregateResponse>>, ManagerApiError> {
    let result = app_state.admin().provider.list_providers().await?;
    Ok(HttpResult::new(
        result
            .into_iter()
            .map(ProviderAggregateResponse::from)
            .collect(),
    ))
}

async fn list_summary(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ProviderSummaryItem>>, ManagerApiError> {
    let result = app_state.admin().provider.list_provider_summaries().await?;
    Ok(HttpResult::new(result))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InserPayload {
    pub name: String,
    pub key: String,
    pub is_enabled: Option<bool>,
    pub initial_source: Option<UpstreamSourcePayload>,
    pub credential_selection_mode: Option<ProviderApiKeyMode>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateProviderPayload {
    pub expected_revision: i64,
    pub name: String,
    pub is_enabled: Option<bool>,
    pub credential_selection_mode: Option<ProviderApiKeyMode>,
    #[serde(default, with = "serde_with::rust::double_option")]
    pub default_source_id: Option<Option<i64>>,
    #[serde(default, with = "serde_with::rust::double_option")]
    pub balance_query_config: Option<Option<ProviderBalanceQueryConfig>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateSourcePayload {
    expected_revision: i64,
    profile_type: Option<UpstreamProfileType>,
    reported_cost_profile: Option<ReportedCostProfile>,
    #[serde(default, with = "serde_with::rust::double_option")]
    base_url: Option<Option<String>>,
    use_proxy: Option<bool>,
    chat_completions_enabled: Option<bool>,
    #[serde(default, with = "serde_with::rust::double_option")]
    chat_completions_path_override: Option<Option<String>>,
    embeddings_enabled: Option<bool>,
    #[serde(default, with = "serde_with::rust::double_option")]
    embeddings_path_override: Option<Option<String>>,
    rerank_enabled: Option<bool>,
    #[serde(default, with = "serde_with::rust::double_option")]
    rerank_path_override: Option<Option<String>>,
    is_enabled: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceImpactPayload {
    action: SourceImpactAction,
}

fn source_create_input(payload: UpstreamSourcePayload) -> UpstreamSourceCreateInput {
    payload.into_input()
}

async fn insert(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<InserPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderAggregateResponse>, ManagerApiError> {
    let payload = provider_json_payload(payload)?;
    let created_provider = app_state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            name: payload.name,
            key: payload.key,
            is_enabled: payload.is_enabled,
            initial_source: payload.initial_source.map(source_create_input),
            provider_api_key_mode: payload.credential_selection_mode,
        })
        .await?;

    Ok(HttpResult::new(created_provider.into()))
}

async fn get_provider(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ProviderAggregateResponse>, ManagerApiError> {
    let provider = app_state.admin().provider.get_provider(id).await?;

    Ok(HttpResult::new(provider.into()))
}

async fn update_provider(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(payload): Json<UpdateProviderPayload>,
) -> Result<HttpResult<ProviderAggregateResponse>, ManagerApiError> {
    if payload
        .balance_query_config
        .as_ref()
        .and_then(Option::as_ref)
        .is_some_and(|config| config.use_proxy)
    {
        app_state
            .infra()
            .provider_client(true)
            .await
            .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    }
    let updated_provider = app_state
        .admin()
        .provider
        .update_provider(
            id,
            ProviderUpdateInput {
                expected_revision: payload.expected_revision,
                name: payload.name,
                is_enabled: payload.is_enabled,
                provider_api_key_mode: payload.credential_selection_mode,
                default_source_id: payload.default_source_id,
                balance_query_config: payload.balance_query_config,
            },
        )
        .await?;

    Ok(HttpResult::new(updated_provider.into()))
}

async fn create_source(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    payload: Result<Json<UpstreamSourcePayload>, JsonRejection>,
) -> Result<HttpResult<UpstreamSourceResponse>, ManagerApiError> {
    let payload = provider_json_payload(payload)?;
    let source = app_state
        .admin()
        .provider
        .create_source(provider_id, source_create_input(payload))
        .await?;
    Ok(HttpResult::new(source.into()))
}

async fn update_source(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    payload: Result<Json<UpdateSourcePayload>, JsonRejection>,
) -> Result<HttpResult<UpstreamSourceResponse>, ManagerApiError> {
    let payload = provider_json_payload(payload)?;
    if payload.profile_type.is_some() {
        return Err(ManagerApiError::ParamInvalid(Some(
            "upstream source profile_type is immutable after creation".to_string(),
        )));
    }
    let source = app_state
        .admin()
        .provider
        .update_source(
            provider_id,
            source_id,
            UpstreamSourceUpdateInput {
                expected_revision: payload.expected_revision,
                reported_cost_profile: payload.reported_cost_profile,
                base_url: payload.base_url,
                use_proxy: payload.use_proxy,
                chat_completions_enabled: payload.chat_completions_enabled,
                chat_completions_path_override: payload.chat_completions_path_override,
                embeddings_enabled: payload.embeddings_enabled,
                embeddings_path_override: payload.embeddings_path_override,
                rerank_enabled: payload.rerank_enabled,
                rerank_path_override: payload.rerank_path_override,
                is_enabled: payload.is_enabled,
            },
        )
        .await?;
    Ok(HttpResult::new(source.into()))
}

async fn preview_source_deletion(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
) -> Result<HttpResult<SourceImpactReport>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .preview_source_impact(provider_id, source_id, SourceImpactAction::Delete)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplySourceDeletionRequest {
    contract_version: u16,
    state_fingerprint: String,
}

async fn apply_source_deletion(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    payload: Result<Json<ApplySourceDeletionRequest>, JsonRejection>,
) -> Result<HttpResult<()>, ManagerApiError> {
    let payload = provider_json_payload(payload)?;
    let state_fingerprint =
        LogicalPublicNameImpactFingerprint::parse_hex(&payload.state_fingerprint)
            .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    app_state
        .admin()
        .provider
        .apply_source_deletion(
            provider_id,
            source_id,
            payload.contract_version,
            state_fingerprint,
        )
        .await?;
    Ok(HttpResult::new(()))
}

async fn preview_source_impact(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<SourceImpactPayload>,
) -> Result<HttpResult<SourceImpactReport>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .preview_source_impact(provider_id, source_id, payload.action)
            .await?,
    ))
}

async fn get_provider_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ProviderDetailResponse>, ManagerApiError> {
    let detail = app_state
        .admin()
        .provider
        .get_provider_detail(id, &app_state.admin().model, &app_state.admin().fx_rate)
        .await?;
    Ok(HttpResult::new(detail.into()))
}

mod check;

#[cfg(test)]
use check::{
    base_error_message, build_bootstrap_response, build_provider_check_request,
    generated_provider_name, perform_provider_check, provider_check_patch_error,
    resolve_bootstrap_identity,
};
use check::{bootstrap_provider, check_provider};

// Removed full_commit function as Provider::full_commit is no longer available.

async fn list_provider_details(
    State(app_state): State<Arc<AppState>>,
) -> Result<(StatusCode, HttpResult<Vec<ProviderDetailResponse>>), ManagerApiError> {
    let provider_details = app_state
        .admin()
        .provider
        .list_provider_details(&app_state.admin().model, &app_state.admin().fx_rate)
        .await?
        .into_iter()
        .map(ProviderDetailResponse::from)
        .collect();

    Ok((StatusCode::OK, HttpResult::new(provider_details)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateProviderCredentialPayload {
    api_key: String,
    description: Option<String>,
}

async fn add_provider_credential(
    State(app_state): State<Arc<AppState>>, // Added AppState
    Path(provider_id): Path<i64>,
    Json(payload): Json<CreateProviderCredentialPayload>,
) -> Result<HttpResult<ProviderCredentialSummary>, ManagerApiError> {
    let created_key = app_state
        .admin()
        .provider
        .create_provider_credential(
            provider_id,
            CreateProviderCredentialInput {
                api_key: payload.api_key,
                description: payload.description,
            },
        )
        .await?;

    Ok(HttpResult::new(created_key))
}

async fn list_provider_credentials(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
) -> Result<HttpResult<Vec<ProviderCredentialSummary>>, ManagerApiError> {
    let keys = app_state
        .admin()
        .provider
        .list_provider_credentials(provider_id)
        .await?;

    Ok(HttpResult::new(keys))
}

async fn get_provider_credential(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<ProviderCredentialSummary>, ManagerApiError> {
    let key = app_state
        .admin()
        .provider
        .get_provider_credential(provider_id, key_id)
        .await?;

    Ok(HttpResult::new(key))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateProviderCredentialPayload {
    description: Option<String>, // To clear description, send null or handle empty string as None
    is_enabled: bool,
}

async fn reveal_provider_credential(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    Path((provider_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<ProviderCredentialReveal>, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    let revealed = app_state
        .admin()
        .provider
        .reveal_provider_credential(provider_id, key_id)
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(HttpResult::new(revealed))
}

async fn update_provider_credential(
    State(app_state): State<Arc<AppState>>, // Added AppState
    Path((provider_id, key_id)): Path<(i64, i64)>,
    Json(payload): Json<UpdateProviderCredentialPayload>,
) -> Result<HttpResult<ProviderCredentialSummary>, ManagerApiError> {
    let updated_key = app_state
        .admin()
        .provider
        .update_provider_credential(
            provider_id,
            key_id,
            UpdateProviderCredentialInput {
                description: payload.description,
                is_enabled: payload.is_enabled,
            },
        )
        .await?;

    Ok(HttpResult::new(updated_key))
}

async fn delete_provider_credential(
    State(app_state): State<Arc<AppState>>, // Added AppState
    Path((provider_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<()>, ManagerApiError> {
    app_state
        .admin()
        .provider
        .delete_provider_credential(provider_id, key_id)
        .await?;

    Ok(HttpResult::new(()))
}

pub(super) fn create_provider_router() -> StateRouter {
    create_state_router().nest(
        "/provider",
        create_state_router()
            .route("/", post(insert))
            .route("/bootstrap", post(bootstrap_provider))
            // .route("/commit", post(full_commit)) // Removed full_commit route
            .route("/summary/list", get(list_summary))
            .route("/balance-query/options", get(balance::options))
            .route("/balances/query", post(balance::query))
            .route("/list", get(list))
            .route("/detail/list", get(list_provider_details))
            .route("/{id}", get(get_provider))
            .route("/{id}/detail", get(get_provider_detail))
            .route("/{id}/sources", post(create_source))
            .route("/{id}/sources/{source_id}", put(update_source))
            .route(
                "/{id}/sources/{source_id}/model-impact",
                post(preview_source_impact),
            )
            .route(
                "/{id}/sources/{source_id}/deletion/preview",
                post(preview_source_deletion),
            )
            .route(
                "/{id}/sources/{source_id}/deletion/apply",
                post(apply_source_deletion),
            )
            .route("/{id}/sources/{source_id}/check", post(check_provider))
            .route("/{id}", put(update_provider))
            .route(
                "/{id}/deletion/preview",
                post(super::lifecycle::preview_provider_deletion),
            )
            .route(
                "/{id}/deletion/apply",
                post(super::lifecycle::apply_provider_deletion),
            )
            // Provider Credential routes. Rotation creates a new identity;
            // existing Secret material has no replacement endpoint.
            .route(
                "/{id}/credentials",
                get(list_provider_credentials).post(add_provider_credential),
            )
            .route(
                "/{id}/credentials/{key_id}",
                get(get_provider_credential)
                    .put(update_provider_credential)
                    .delete(delete_provider_credential),
            )
            .route(
                "/{id}/credentials/{key_id}/reveal",
                post(reveal_provider_credential),
            ),
    )
}

#[cfg(test)]
async fn provider_model_details(
    app_state: &AppState,
    provider_id: i64,
) -> Result<Vec<ProviderModelDetailResponse>, ManagerApiError> {
    Ok(app_state
        .admin()
        .provider
        .get_provider_detail(
            provider_id,
            &app_state.admin().model,
            &app_state.admin().fx_rate,
        )
        .await?
        .models
        .into_iter()
        .map(Into::into)
        .collect())
}

#[cfg(test)]
mod tests;
