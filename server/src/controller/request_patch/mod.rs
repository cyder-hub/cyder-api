use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};

use crate::{
    service::{
        admin::request_patch::{
            RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminVariantAggregate,
        },
        app_state::{AppState, StateRouter, create_state_router},
        request_patch::resolve_request_patch_plan,
    },
    utils::HttpResult,
};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelType},
    logical_model::LogicalPublicNameImpactFingerprint,
    request_patch::{RequestPatchEvaluation, RequestPatchVariantInput},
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
#[serde(
    tag = "operation",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum RequestPatchMutationPreviewPayload {
    Create {
        input: RequestPatchVariantInput,
    },
    Replace {
        variant_id: i64,
        input: RequestPatchVariantInput,
    },
    Delete {
        variant_id: i64,
    },
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "operation",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum RequestPatchMutationApplyPayload {
    Create {
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: String,
    },
    Replace {
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: String,
    },
    Delete {
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: String,
    },
}

fn parse_state_fingerprint(
    value: &str,
) -> Result<LogicalPublicNameImpactFingerprint, ManagerApiError> {
    LogicalPublicNameImpactFingerprint::parse_hex(value)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestPatchExplainQuery {
    request_contract: ApiRequestContractId,
    suffix: Option<String>,
}

#[derive(Debug, Serialize)]
struct RequestPatchExplainResponse {
    historical_snapshot: bool,
    provider_id: i64,
    channel_type: ChannelType,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<String>,
    evaluation: RequestPatchEvaluation,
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

async fn preview_mutation(
    app_state: &AppState,
    provider_id: i64,
    model_id: Option<i64>,
    payload: RequestPatchMutationPreviewPayload,
) -> Result<RequestPatchAdminPublicNameMutationPreview, ManagerApiError> {
    let service = &app_state.admin().request_patch;
    Ok(match payload {
        RequestPatchMutationPreviewPayload::Create { input } => {
            service
                .preview_create_public_names(provider_id, model_id, input)
                .await?
        }
        RequestPatchMutationPreviewPayload::Replace { variant_id, input } => {
            service
                .preview_replace_public_names(provider_id, model_id, variant_id, input)
                .await?
        }
        RequestPatchMutationPreviewPayload::Delete { variant_id } => {
            service
                .preview_delete_public_names(provider_id, model_id, variant_id)
                .await?
        }
    })
}

async fn preview_provider_mutation(
    State(app_state): State<Arc<AppState>>,
    Path(provider_id): Path<i64>,
    Json(payload): Json<RequestPatchMutationPreviewPayload>,
) -> Result<HttpResult<RequestPatchAdminPublicNameMutationPreview>, ManagerApiError> {
    Ok(HttpResult::new(
        preview_mutation(&app_state, provider_id, None, payload).await?,
    ))
}

async fn preview_model_mutation(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, model_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchMutationPreviewPayload>,
) -> Result<HttpResult<RequestPatchAdminPublicNameMutationPreview>, ManagerApiError> {
    Ok(HttpResult::new(
        preview_mutation(&app_state, provider_id, Some(model_id), payload).await?,
    ))
}

async fn apply_mutation(
    app_state: &AppState,
    provider_id: i64,
    model_id: Option<i64>,
    payload: RequestPatchMutationApplyPayload,
    actor: &VerifiedOperationActor,
) -> Result<RequestPatchAdminVariantAggregate, ManagerApiError> {
    let service = &app_state.admin().request_patch;
    Ok(match payload {
        RequestPatchMutationApplyPayload::Create {
            variant_id,
            input,
            contract_version,
            state_fingerprint,
        } => {
            service
                .apply_create_audited(
                    actor,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                    contract_version,
                    parse_state_fingerprint(&state_fingerprint)?,
                )
                .await?
        }
        RequestPatchMutationApplyPayload::Replace {
            variant_id,
            input,
            contract_version,
            state_fingerprint,
        } => {
            service
                .apply_replace_audited(
                    actor,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                    contract_version,
                    parse_state_fingerprint(&state_fingerprint)?,
                )
                .await?
        }
        RequestPatchMutationApplyPayload::Delete {
            variant_id,
            contract_version,
            state_fingerprint,
        } => {
            service
                .apply_delete_audited(
                    actor,
                    provider_id,
                    model_id,
                    variant_id,
                    contract_version,
                    parse_state_fingerprint(&state_fingerprint)?,
                )
                .await?
        }
    })
}

async fn apply_provider_mutation(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(provider_id): Path<i64>,
    Json(payload): Json<RequestPatchMutationApplyPayload>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        apply_mutation(&app_state, provider_id, None, payload, &actor).await?,
    ))
}

async fn apply_model_mutation(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path((provider_id, model_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchMutationApplyPayload>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        apply_mutation(&app_state, provider_id, Some(model_id), payload, &actor).await?,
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
        historical_snapshot: false,
        provider_id,
        channel_type: provider.channel_type,
        request_contract: query.request_contract,
        model_id,
        suffix: query.suffix,
        evaluation,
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
            "/provider/{provider_id}/request-patches/preview",
            post(preview_provider_mutation),
        )
        .route(
            "/provider/{provider_id}/request-patches/apply",
            post(apply_provider_mutation),
        )
        .route(
            "/provider/{provider_id}/request-patches/explain",
            get(explain_provider_variants),
        )
        .route(
            "/provider/{provider_id}/request-patches/{variant_id}",
            put(replace_provider_variant),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches",
            get(list_model_variants).post(create_model_variant),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches/preview",
            post(preview_model_mutation),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches/apply",
            post(apply_model_mutation),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches/explain",
            get(explain_model_variants),
        )
        .route(
            "/provider/{provider_id}/models/{model_id}/request-patches/{variant_id}",
            put(replace_model_variant),
        )
}

#[cfg(test)]
mod tests;
