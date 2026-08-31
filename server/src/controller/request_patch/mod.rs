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
            RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminVariantAggregate,
        },
        app_state::{AppState, StateRouter, create_state_router},
        request_patch::resolve_request_patch_plan,
    },
    crate::utils::HttpResult,
    cyder_domain::{
        logical_model::LogicalPublicNameImpactFingerprint,
        request_patch::{RequestPatchEvaluation, RequestPatchVariantInput},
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

async fn preview_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchMutationPreviewPayload>,
) -> Result<HttpResult<RequestPatchAdminPublicNameMutationPreview>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    let service = &app_state.admin().request_patch;
    let preview = match payload {
        RequestPatchMutationPreviewPayload::Create { input } => {
            service
                .preview_source_variant_creation(source_id, input)
                .await?
        }
        RequestPatchMutationPreviewPayload::Replace { variant_id, input } => {
            service
                .preview_source_variant_public_name_mutation(source_id, variant_id, input)
                .await?
        }
        RequestPatchMutationPreviewPayload::Delete { variant_id } => {
            service
                .preview_source_variant_deletion(source_id, variant_id)
                .await?
        }
    };
    Ok(HttpResult::new(preview))
}

async fn apply_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((provider_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchMutationApplyPayload>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    app_state
        .admin()
        .request_patch
        .validate_source_route(provider_id, source_id)
        .await?;
    let service = &app_state.admin().request_patch;
    let aggregate = match payload {
        RequestPatchMutationApplyPayload::Create {
            variant_id,
            input,
            contract_version,
            state_fingerprint,
        } => {
            service
                .apply_source_variant_creation(
                    source_id,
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
                .apply_source_variant_public_name_mutation(
                    source_id,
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
                .apply_source_variant_deletion(
                    source_id,
                    variant_id,
                    contract_version,
                    parse_state_fingerprint(&state_fingerprint)?,
                )
                .await?
        }
    };
    Ok(HttpResult::new(aggregate))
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

async fn preview_model_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchMutationPreviewPayload>,
) -> Result<HttpResult<RequestPatchAdminPublicNameMutationPreview>, ManagerApiError> {
    let service = &app_state.admin().request_patch;
    let preview = match payload {
        RequestPatchMutationPreviewPayload::Create { input } => {
            service
                .preview_model_source_variant_creation(model_id, source_id, input)
                .await?
        }
        RequestPatchMutationPreviewPayload::Replace { variant_id, input } => {
            service
                .preview_model_source_variant_public_name_mutation(
                    model_id, source_id, variant_id, input,
                )
                .await?
        }
        RequestPatchMutationPreviewPayload::Delete { variant_id } => {
            service
                .preview_model_source_variant_deletion(model_id, source_id, variant_id)
                .await?
        }
    };
    Ok(HttpResult::new(preview))
}

async fn apply_model_source_request_patch_variant(
    State(app_state): State<Arc<AppState>>,
    Path((model_id, source_id)): Path<(i64, i64)>,
    Json(payload): Json<RequestPatchMutationApplyPayload>,
) -> Result<HttpResult<RequestPatchAdminVariantAggregate>, ManagerApiError> {
    let service = &app_state.admin().request_patch;
    let aggregate = match payload {
        RequestPatchMutationApplyPayload::Create {
            variant_id,
            input,
            contract_version,
            state_fingerprint,
        } => {
            service
                .apply_model_source_variant_creation(
                    model_id,
                    source_id,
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
                .apply_model_source_variant_public_name_mutation(
                    model_id,
                    source_id,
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
                .apply_model_source_variant_deletion(
                    model_id,
                    source_id,
                    variant_id,
                    contract_version,
                    parse_state_fingerprint(&state_fingerprint)?,
                )
                .await?
        }
    };
    Ok(HttpResult::new(aggregate))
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
            "/provider/{provider_id}/sources/{source_id}/request_patch/apply",
            post(apply_source_request_patch_variant),
        )
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch/explain",
            get(explain_source_request_patch_variants),
        )
        .route(
            "/provider/{provider_id}/sources/{source_id}/request_patch/variants/{variant_id}",
            put(update_source_request_patch_variant),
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
            "/model/{model_id}/sources/{source_id}/request_patch/apply",
            post(apply_model_source_request_patch_variant),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch/explain",
            get(explain_model_source_request_patch_variants),
        )
        .route(
            "/model/{model_id}/sources/{source_id}/request_patch/variants/{variant_id}",
            put(update_model_source_request_patch_variant),
        )
}

#[cfg(test)]
mod tests;
