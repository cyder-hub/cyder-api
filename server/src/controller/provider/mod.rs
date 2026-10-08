use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension as AuditExtension;
use std::sync::Arc;

use axum::{
    Extension,
    extract::{Json, Path, State, rejection::JsonRejection},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

use crate::{
    service::{
        admin::{
            model::ModelDetail,
            provider::{
                BootstrapProviderCommand, ChannelSwitchPreview, CreateProviderCredentialInput,
                ProviderAdminDetail, ProviderModelAdminDetail, ProviderUpdateInput,
                ProviderUpsertInput, UpdateProviderCredentialInput,
            },
            request_patch::RequestPatchAdminVariantAggregate,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::{HttpResult, auth::ManagerAuthContext},
};
use cyder_database::provider::BootstrapProviderResult;
use cyder_domain::{
    channel::{CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelDefinition, ChannelType},
    enums::ProviderApiKeyMode,
    provider::{
        ProviderAggregate, ProviderCredentialSummary, ProviderSummaryItem,
        balance::ProviderBalanceQueryConfig,
    },
};

use super::{ManagerApiError, auth::authorize_secret_governance_command};

mod balance;
mod check;
mod model_discovery;
mod model_import;

#[derive(Serialize)]
struct ChannelDefinitionResponse {
    config_structure_version: u32,
    #[serde(flatten)]
    definition: ChannelDefinition,
}

#[derive(Serialize)]
struct ProviderModelDetailResponse {
    #[serde(flatten)]
    detail: ModelDetail,
}

impl From<ProviderModelAdminDetail> for ProviderModelDetailResponse {
    fn from(detail: ProviderModelAdminDetail) -> Self {
        Self {
            detail: detail.detail,
        }
    }
}

#[derive(Serialize)]
struct ProviderDetailResponse {
    provider: ProviderAggregate,
    models: Vec<ProviderModelDetailResponse>,
    provider_credentials: Vec<ProviderCredentialSummary>,
    request_patch_variants: Vec<RequestPatchAdminVariantAggregate>,
}

impl From<ProviderAdminDetail> for ProviderDetailResponse {
    fn from(detail: ProviderAdminDetail) -> Self {
        Self {
            provider: detail.provider,
            models: detail.models.into_iter().map(Into::into).collect(),
            provider_credentials: detail.provider_credentials,
            request_patch_variants: detail.request_patch_variants,
        }
    }
}

async fn list_channel_definitions()
-> Result<HttpResult<Vec<ChannelDefinitionResponse>>, ManagerApiError> {
    Ok(HttpResult::new(
        ChannelType::ALL
            .into_iter()
            .map(|channel_type| ChannelDefinitionResponse {
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                definition: channel_type.definition(),
            })
            .collect(),
    ))
}

async fn list(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ProviderAggregate>>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().provider.list_providers().await?,
    ))
}

async fn list_summary(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ProviderSummaryItem>>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().provider.list_provider_summaries().await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InsertProviderPayload {
    name: String,
    provider_key: String,
    #[serde(default = "default_true")]
    is_enabled: bool,
    #[serde(default)]
    credential_selection_mode: ProviderApiKeyMode,
    channel_type: ChannelType,
    channel_config: ChannelConfig,
}

fn default_true() -> bool {
    true
}

async fn insert(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    payload: Result<Json<InsertProviderPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderAggregate>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .create_provider_audited(
                &actor,
                ProviderUpsertInput {
                    name: payload.name,
                    key: payload.provider_key,
                    is_enabled: payload.is_enabled,
                    credential_selection_mode: payload.credential_selection_mode,
                    channel_type: payload.channel_type,
                    channel_config: payload.channel_config,
                },
            )
            .await?,
    ))
}

async fn get_provider(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ProviderAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state.admin().provider.get_provider(id).await?,
    ))
}

async fn delete_provider(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    Path(id): Path<i64>,
) -> Result<HttpResult<()>, ManagerApiError> {
    app_state
        .admin()
        .provider
        .delete_provider_audited(&actor, id)
        .await?;
    Ok(HttpResult::new(()))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateProviderPayload {
    expected_revision: i64,
    name: String,
    is_enabled: bool,
    credential_selection_mode: ProviderApiKeyMode,
    channel_type: ChannelType,
    channel_config: ChannelConfig,
    #[serde(default, with = "serde_with::rust::double_option")]
    balance_query_config: Option<Option<ProviderBalanceQueryConfig>>,
}

async fn update_provider(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateProviderPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderAggregate>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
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
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .update_provider_audited(
                &actor,
                id,
                ProviderUpdateInput {
                    expected_revision: payload.expected_revision,
                    name: payload.name,
                    is_enabled: payload.is_enabled,
                    credential_selection_mode: payload.credential_selection_mode,
                    channel_type: payload.channel_type,
                    channel_config: payload.channel_config,
                    balance_query_config: payload.balance_query_config,
                },
            )
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelSwitchPreviewPayload {
    target_channel_config: ChannelConfig,
}

async fn preview_channel_switch(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<ChannelSwitchPreviewPayload>, JsonRejection>,
) -> Result<HttpResult<ChannelSwitchPreview>, ManagerApiError> {
    let Json(payload) = provider_json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .preview_channel_switch(id, payload.target_channel_config)
            .await?,
    ))
}

async fn get_provider_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ProviderDetailResponse>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .get_provider_detail(id, &app_state.admin().model, &app_state.admin().fx_rate)
            .await?
            .into(),
    ))
}

async fn list_provider_details(
    State(app_state): State<Arc<AppState>>,
) -> Result<(StatusCode, HttpResult<Vec<ProviderDetailResponse>>), ManagerApiError> {
    let details = app_state
        .admin()
        .provider
        .list_provider_details(&app_state.admin().model, &app_state.admin().fx_rate)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok((StatusCode::OK, HttpResult::new(details)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateProviderCredentialPayload {
    api_key: String,
    description: Option<String>,
}

async fn add_provider_credential(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    Path(provider_id): Path<i64>,
    Json(payload): Json<CreateProviderCredentialPayload>,
) -> Result<HttpResult<ProviderCredentialSummary>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .create_provider_credential_audited(
                &actor,
                provider_id,
                CreateProviderCredentialInput {
                    api_key: payload.api_key,
                    description: payload.description,
                },
            )
            .await?,
    ))
}

async fn list_provider_credentials(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
) -> Result<HttpResult<Vec<ProviderCredentialSummary>>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .list_provider_credentials(provider_id)
            .await?,
    ))
}

async fn get_provider_credential(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<ProviderCredentialSummary>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .get_provider_credential(provider_id, key_id)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateProviderCredentialPayload {
    description: Option<String>,
    is_enabled: bool,
}

async fn reveal_provider_credential(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    Path((provider_id, key_id)): Path<(i64, i64)>,
) -> Result<Response, Response> {
    authorize_secret_governance_command(&app_state, &auth_context)?;
    app_state
        .admin()
        .provider
        .reveal_provider_credential_audited(&actor, provider_id, key_id)
        .await
        .map(|access| {
            access
                .guard
                .protect(HttpResult::new(access.value).into_response())
        })
        .map_err(|error| ManagerApiError::from(error).into_response())
}

async fn update_provider_credential(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    Path((provider_id, key_id)): Path<(i64, i64)>,
    Json(payload): Json<UpdateProviderCredentialPayload>,
) -> Result<HttpResult<ProviderCredentialSummary>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .provider
            .update_provider_credential_audited(
                &actor,
                provider_id,
                key_id,
                UpdateProviderCredentialInput {
                    description: payload.description,
                    is_enabled: payload.is_enabled,
                },
            )
            .await?,
    ))
}

async fn delete_provider_credential(
    State(app_state): State<Arc<AppState>>,
    AuditExtension(actor): AuditExtension<VerifiedOperationActor>,
    Path((provider_id, key_id)): Path<(i64, i64)>,
) -> Result<HttpResult<()>, ManagerApiError> {
    app_state
        .admin()
        .provider
        .delete_provider_credential_audited(&actor, provider_id, key_id)
        .await?;
    Ok(HttpResult::new(()))
}

fn provider_json_payload<T>(
    payload: Result<Json<T>, JsonRejection>,
) -> Result<Json<T>, ManagerApiError> {
    payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Provider payload: {}",
            error.body_text()
        )))
    })
}

pub(super) fn create_provider_router() -> StateRouter {
    create_state_router().nest(
        "/provider",
        create_state_router()
            .merge(model_discovery::router())
            .merge(model_import::router())
            .route("/", post(insert))
            .route("/bootstrap", post(check::bootstrap_provider))
            .route("/channel-definitions", get(list_channel_definitions))
            .route("/summary/list", get(list_summary))
            .route("/balance-query/options", get(balance::options))
            .route("/balances/query", post(balance::query))
            .route("/list", get(list))
            .route("/detail/list", get(list_provider_details))
            .route(
                "/{id}",
                get(get_provider)
                    .put(update_provider)
                    .delete(delete_provider),
            )
            .route("/{id}/detail", get(get_provider_detail))
            .route("/{id}/channel-switch/preview", post(preview_channel_switch))
            .route("/{id}/check", post(check::check_provider_route))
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BootstrapProviderPayload {
    provider_key: String,
    name: String,
    channel_type: ChannelType,
    channel_config: ChannelConfig,
    #[serde(default)]
    credential_selection_mode: ProviderApiKeyMode,
    credential: String,
    credential_description: Option<String>,
    #[serde(default)]
    perform_check: bool,
}

#[derive(Serialize)]
struct BootstrapProviderResponse {
    #[serde(flatten)]
    persisted: BootstrapProviderResult,
    check_result: Option<check::ProviderCheckResult>,
}

#[cfg(test)]
mod tests;
