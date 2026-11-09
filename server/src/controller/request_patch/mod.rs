use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    routing::{get, put},
};
use serde::{Deserialize, Serialize};

use crate::{
    service::{
        admin::request_patch::RequestPatchAdminVariantAggregate,
        app_state::{AppState, StateRouter, create_state_router},
        request_patch::resolve_request_patch_plan,
    },
    utils::HttpResult,
};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelType},
    request_patch::RequestPatchVariantInput,
};

use super::ManagerApiError;

#[derive(Debug, Serialize)]
struct RequestPatchVariantListResponse {
    provider_id: i64,
    model_id: Option<i64>,
    variants: Vec<RequestPatchAdminVariantAggregate>,
    variant_count: usize,
    rule_count: usize,
}

impl RequestPatchVariantListResponse {
    fn new(
        provider_id: i64,
        model_id: Option<i64>,
        variants: Vec<RequestPatchAdminVariantAggregate>,
    ) -> Self {
        let rule_count = variants.iter().map(|item| item.rules.len()).sum();
        Self {
            provider_id,
            model_id,
            variant_count: variants.len(),
            rule_count,
            variants,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestPatchExplainQuery {
    #[serde(deserialize_with = "deserialize_patch_contract")]
    request_contract: ApiRequestContractId,
    suffix: Option<String>,
}

fn deserialize_patch_contract<'de, D>(deserializer: D) -> Result<ApiRequestContractId, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let contract = ApiRequestContractId::deserialize(deserializer)?;
    if !contract.accepts_patch() {
        return Err(serde::de::Error::custom(
            "request contract does not accept Patch rules",
        ));
    }
    Ok(contract)
}

#[derive(Debug, Serialize)]
struct RequestPatchExplainResponse {
    provider_id: i64,
    channel_type: ChannelType,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<String>,
    evaluation: serde_json::Value,
}

async fn list_provider_variants(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
) -> Result<HttpResult<RequestPatchVariantListResponse>, ManagerApiError> {
    let variants = app_state
        .admin()
        .request_patch
        .list_provider_variants(provider_id)
        .await?;
    Ok(HttpResult::new(RequestPatchVariantListResponse::new(
        provider_id,
        None,
        variants,
    )))
}

async fn list_model_variants(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, model_id)): Path<(i64, i64)>,
) -> Result<HttpResult<RequestPatchVariantListResponse>, ManagerApiError> {
    let variants = app_state
        .admin()
        .request_patch
        .list_model_variants(provider_id, model_id)
        .await?;
    Ok(HttpResult::new(RequestPatchVariantListResponse::new(
        provider_id,
        Some(model_id),
        variants,
    )))
}

async fn create_provider_variant(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(provider_id): Path<i64>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .create_variant_audited(&actor, provider_id, None, input)
            .await?,
    ))
}

async fn create_model_variant(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((provider_id, model_id)): Path<(i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .create_variant_audited(&actor, provider_id, Some(model_id), input)
            .await?,
    ))
}

async fn replace_provider_variant(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((provider_id, variant_id)): Path<(i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .replace_variant_audited(&actor, provider_id, None, variant_id, input)
            .await?,
    ))
}

async fn replace_model_variant(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((provider_id, model_id, variant_id)): Path<(i64, i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .replace_variant_audited(&actor, provider_id, Some(model_id), variant_id, input)
            .await?,
    ))
}

async fn delete_provider_variant(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((provider_id, variant_id)): Path<(i64, i64)>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .delete_variant_audited(&actor, provider_id, None, variant_id)
            .await?,
    ))
}
async fn delete_model_variant(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((provider_id, model_id, variant_id)): Path<(i64, i64, i64)>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .delete_variant_audited(&actor, provider_id, Some(model_id), variant_id)
            .await?,
    ))
}

async fn build_explain_response(
    app_state: &AppState,
    provider_id: i64,
    model_id: Option<i64>,
    query: RequestPatchExplainQuery,
) -> Result<RequestPatchExplainResponse, ManagerApiError> {
    let provider = app_state.admin().provider.get_provider(provider_id).await?;
    if let Some(model_id) = model_id {
        app_state
            .admin()
            .request_patch
            .list_model_variants(provider_id, model_id)
            .await?;
    }
    let variants = app_state.catalog().get_request_patch_variants().await?;
    let evaluation = resolve_request_patch_plan(
        variants.as_slice(),
        provider_id,
        provider.channel_type,
        query.request_contract,
        model_id,
        query.suffix.as_deref(),
    );
    Ok(RequestPatchExplainResponse {
        provider_id,
        channel_type: provider.channel_type,
        request_contract: query.request_contract,
        model_id,
        suffix: query.suffix,
        evaluation: view::explain_evaluation(&evaluation)
            .map_err(|_| ManagerApiError::InternalServerError(None))?,
    })
}

async fn explain_provider_variants(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    Query(query): Query<RequestPatchExplainQuery>,
) -> Result<HttpResult<RequestPatchExplainResponse>, ManagerApiError> {
    Ok(HttpResult::new(
        build_explain_response(&app_state, provider_id, None, query).await?,
    ))
}

async fn explain_model_variants(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, model_id)): Path<(i64, i64)>,
    Query(query): Query<RequestPatchExplainQuery>,
) -> Result<HttpResult<RequestPatchExplainResponse>, ManagerApiError> {
    Ok(HttpResult::new(
        build_explain_response(&app_state, provider_id, Some(model_id), query).await?,
    ))
}

pub(super) fn create_request_patch_router() -> StateRouter {
    create_state_router()
        .route(
            "/provider/{provider_id}/request-patches",
            get(list_provider_variants).post(create_provider_variant),
        )
        .route(
            "/provider/{provider_id}/request-patches/explain",
            get(explain_provider_variants),
        )
        .route(
            "/provider/{provider_id}/request-patches/{variant_id}",
            put(replace_provider_variant).delete(delete_provider_variant),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches",
            get(list_model_variants).post(create_model_variant),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches/explain",
            get(explain_model_variants),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches/{variant_id}",
            put(replace_model_variant).delete(delete_model_variant),
        )
}

mod view;

#[cfg(test)]
mod tests;
