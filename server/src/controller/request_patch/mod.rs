use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};

use {
    crate::service::{
        admin::request_patch::{
            RequestPatchAdminVariantAggregate, RequestPatchAdminVariantPreview,
        },
        app_state::{AppState, StateRouter, create_state_router},
        request_patch::{cache_variant_from_preview_input, resolve_request_patch_plan},
    },
    crate::utils::HttpResult,
    cyder_domain::request_patch::{
        RequestPatchEvaluation, RequestPatchRuleInput, RequestPatchVariantInput,
    },
};

use super::ManagerApiError;

#[derive(Debug, Serialize)]
struct RequestPatchVariantListResponse {
    source_id: i64,
    model_id: Option<i64>,
    variants: Vec<RequestPatchAdminVariantAggregate>,
    variant_count: usize,
    rule_count: usize,
}

impl RequestPatchVariantListResponse {
    fn new(
        source_id: i64,
        model_id: Option<i64>,
        variants: Vec<RequestPatchAdminVariantAggregate>,
    ) -> Self {
        let rule_count = variants.iter().map(|item| item.rules.len()).sum();
        Self {
            source_id,
            model_id,
            variant_count: variants.len(),
            rule_count,
            variants,
        }
    }
}

#[derive(Debug, Serialize)]
struct ModelRequestPatchOverviewResponse {
    model_id: i64,
    variants: Vec<RequestPatchAdminVariantAggregate>,
    variant_count: usize,
    rule_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestPatchPreviewPayload {
    variant_id: Option<i64>,
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<String>,
    enabled: bool,
    expose_in_models: bool,
    rules: Vec<RequestPatchRuleInput>,
}

impl From<RequestPatchPreviewPayload> for RequestPatchVariantInput {
    fn from(value: RequestPatchPreviewPayload) -> Self {
        Self {
            source_id: value.source_id,
            model_id: value.model_id,
            suffix: value.suffix,
            enabled: value.enabled,
            expose_in_models: value.expose_in_models,
            rules: value.rules,
        }
    }
}

#[derive(Debug, Serialize)]
struct RequestPatchPreviewResponse {
    historical_snapshot: bool,
    preview: RequestPatchAdminVariantPreview,
    evaluation: Option<RequestPatchEvaluation>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RequestPatchExplainQuery {
    suffix: Option<String>,
}

#[derive(Debug, Serialize)]
struct RequestPatchExplainResponse {
    historical_snapshot: bool,
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<String>,
    evaluation: RequestPatchEvaluation,
}

fn list_response(
    source_id: i64,
    model_id: Option<i64>,
    variants: Vec<RequestPatchAdminVariantAggregate>,
) -> HttpResult<RequestPatchVariantListResponse> {
    HttpResult::new(RequestPatchVariantListResponse::new(
        source_id, model_id, variants,
    ))
}

async fn list_source_request_patch_variants(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
) -> Result<HttpResult<RequestPatchVariantListResponse>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    let variants = app_state
        .admin()
        .request_patch
        .list_source_variants(source_id)
        .await?;
    Ok(list_response(source_id, None, variants))
}

async fn create_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .create_source_variant(source_id, input)
            .await?,
    ))
}

async fn update_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id, variant_id)): Path<(i64, i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .update_source_variant(source_id, variant_id, input)
            .await?,
    ))
}

async fn delete_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id, variant_id)): Path<(i64, i64, i64)>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .delete_source_variant(source_id, variant_id)
            .await?,
    ))
}

async fn preview_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchPreviewPayload>,
) -> Result<HttpResult<RequestPatchPreviewResponse>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    let variant_id = payload.variant_id;
    let input: RequestPatchVariantInput = payload.into();
    let preview = app_state
        .admin()
        .request_patch
        .preview_source_variant(source_id, input, variant_id)
        .await?;
    Ok(HttpResult::new(RequestPatchPreviewResponse {
        historical_snapshot: false,
        preview,
        evaluation: None,
    }))
}

async fn explain_source_request_patch_variants(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    Query(query): Query<RequestPatchExplainQuery>,
) -> Result<HttpResult<RequestPatchExplainResponse>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    Ok(HttpResult::new(
        build_explain_response(&app_state, source_id, None, query.suffix).await?,
    ))
}

async fn list_model_request_patch_variants(
    State(app_state): State<Arc<AppState>>,
    Path(model_id): Path<i64>,
) -> Result<HttpResult<ModelRequestPatchOverviewResponse>, ManagerApiError> {
    let variants = app_state
        .admin()
        .request_patch
        .list_model_variants(model_id)
        .await?;
    let rule_count = variants.iter().map(|item| item.rules.len()).sum();
    Ok(HttpResult::new(ModelRequestPatchOverviewResponse {
        model_id,
        variant_count: variants.len(),
        rule_count,
        variants,
    }))
}

async fn list_model_source_request_patch_variants(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id)): Path<(i64, i64)>,
) -> Result<HttpResult<RequestPatchVariantListResponse>, ManagerApiError> {
    let variants = app_state
        .admin()
        .request_patch
        .list_model_source_variants(model_id, source_id)
        .await?;
    Ok(list_response(source_id, Some(model_id), variants))
}

async fn create_model_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id)): Path<(i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .create_model_source_variant(model_id, source_id, input)
            .await?,
    ))
}

async fn update_model_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id, variant_id)): Path<(i64, i64, i64)>,
    Json(input): Json<RequestPatchVariantInput>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .update_model_source_variant(model_id, source_id, variant_id, input)
            .await?,
    ))
}

async fn delete_model_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id, variant_id)): Path<(i64, i64, i64)>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    Ok(HttpResult::new(
        app_state
            .admin()
            .request_patch
            .delete_model_source_variant(model_id, source_id, variant_id)
            .await?,
    ))
}

async fn preview_model_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchPreviewPayload>,
) -> Result<HttpResult<RequestPatchPreviewResponse>, ManagerApiError> {
    let variant_id = payload.variant_id;
    let input: RequestPatchVariantInput = payload.into();
    let preview = app_state
        .admin()
        .request_patch
        .preview_model_source_variant(model_id, source_id, input.clone(), variant_id)
        .await?;
    let candidate = cache_variant_from_preview_input(&input, variant_id)?;
    let mut variants = app_state
        .catalog()
        .get_request_patch_variants()
        .await?
        .as_ref()
        .clone();
    variants.retain(|variant| {
        variant.id != candidate.id
            && !(variant.source_id == candidate.source_id
                && variant.model_id == candidate.model_id
                && variant.suffix == candidate.suffix)
    });
    let suffix = candidate.suffix.clone();
    variants.push(candidate);
    let evaluation = resolve_request_patch_plan(
        variants.as_slice(),
        source_id,
        Some(model_id),
        suffix.as_deref(),
    );
    Ok(HttpResult::new(RequestPatchPreviewResponse {
        historical_snapshot: false,
        preview,
        evaluation: Some(evaluation),
    }))
}

async fn explain_model_source_request_patch_variants(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id)): Path<(i64, i64)>,
    Query(query): Query<RequestPatchExplainQuery>,
) -> Result<HttpResult<RequestPatchExplainResponse>, ManagerApiError> {
    Ok(HttpResult::new(
        build_explain_response(&app_state, source_id, Some(model_id), query.suffix).await?,
    ))
}

async fn build_explain_response(
    app_state: &AppState,
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<String>,
) -> Result<RequestPatchExplainResponse, ManagerApiError> {
    let variants = app_state.catalog().get_request_patch_variants().await?;
    let evaluation =
        resolve_request_patch_plan(variants.as_slice(), source_id, model_id, suffix.as_deref());
    Ok(RequestPatchExplainResponse {
        historical_snapshot: false,
        source_id,
        model_id,
        suffix,
        evaluation,
    })
}

pub(super) fn create_request_patch_router() -> StateRouter {
    create_state_router()
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch",
            get(list_source_request_patch_variants),
        )
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch/variants",
            post(create_source_request_patch_variant),
        )
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch/preview",
            post(preview_source_request_patch_variant),
        )
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch/explain",
            get(explain_source_request_patch_variants),
        )
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch/variants/{variant_id}",
            put(update_source_request_patch_variant).delete(delete_source_request_patch_variant),
        )
        .route(
            "/model/{model_id}/request_patch",
            get(list_model_request_patch_variants),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch",
            get(list_model_source_request_patch_variants),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch/variants",
            post(create_model_source_request_patch_variant),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch/preview",
            post(preview_model_source_request_patch_variant),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch/explain",
            get(explain_model_source_request_patch_variants),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch/variants/{variant_id}",
            put(update_model_source_request_patch_variant)
                .delete(delete_model_source_request_patch_variant),
        )
}

#[cfg(test)]
mod tests;
