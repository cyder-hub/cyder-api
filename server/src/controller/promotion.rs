use std::{collections::HashMap, sync::Arc};

use axum::{
    Json,
    extract::{Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    cost::promotion::{
        PromotionMultiplier, PromotionPhase, PromotionScope, PromotionSnapshot, PromotionTarget,
    },
    database::promotion::PromotionRepositoryError,
    service::{
        admin::promotion::{
            CreatePromotionCommand, EffectivePromotionSelection, ListPromotionsCommand,
            PromotionAdminError, PromotionDetail, PromotionLifecycleCommand, PromotionListPage,
            UpdatePromotionCommand,
        },
        app_state::{AppState, StateRouter, create_state_router},
        cache::types::CacheModelsCatalog,
        catalog::CatalogPromotionWinnerScope,
    },
    utils::HttpResult,
};

#[derive(Debug)]
struct PromotionHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl PromotionHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1510,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: 1511,
            message: message.into(),
        }
    }

    fn conflict(code: usize, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "Promotion operation failed".to_string(),
        }
    }
}

impl From<PromotionAdminError> for PromotionHttpError {
    fn from(error: PromotionAdminError) -> Self {
        match error {
            PromotionAdminError::Validation(error) => Self::validation(error.to_string()),
            PromotionAdminError::NotFound { promotion_id } => {
                Self::not_found(format!("Promotion {promotion_id} was not found"))
            }
            PromotionAdminError::Catalog(_) => Self::internal(),
            PromotionAdminError::Repository(error) => match error {
                PromotionRepositoryError::Validation(error) => Self::validation(error.to_string()),
                PromotionRepositoryError::NotFound(target) => {
                    Self::not_found(format!("Promotion resource {target:?} was not found"))
                }
                PromotionRepositoryError::RevisionConflict {
                    promotion_id,
                    expected,
                } => Self::conflict(
                    1512,
                    format!("Promotion {promotion_id} revision conflict; expected {expected}"),
                ),
                PromotionRepositoryError::TimelineConflict { .. }
                | PromotionRepositoryError::StateConflict { .. } => {
                    Self::conflict(1513, error.to_string())
                }
                PromotionRepositoryError::BackdatedStart => Self::validation(error.to_string()),
                PromotionRepositoryError::Database { .. }
                | PromotionRepositoryError::Persistence(_) => Self::internal(),
            },
        }
    }
}

impl IntoResponse for PromotionHttpError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({
                "code": self.code,
                "msg": self.message,
            })),
        )
            .into_response()
    }
}

fn json_payload<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, PromotionHttpError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|error| PromotionHttpError::validation(format!("invalid JSON body: {error}")))
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(
    tag = "scope",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum PromotionTargetPayload {
    Provider { provider_id: i64 },
    Model { model_id: i64 },
}

impl TryFrom<PromotionTargetPayload> for PromotionTarget {
    type Error = PromotionHttpError;

    fn try_from(value: PromotionTargetPayload) -> Result<Self, Self::Error> {
        match value {
            PromotionTargetPayload::Provider { provider_id } => {
                PromotionTarget::provider(provider_id)
            }
            PromotionTargetPayload::Model { model_id } => PromotionTarget::model(model_id),
        }
        .map_err(|error| PromotionHttpError::validation(error.to_string()))
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreatePromotionRequest {
    name: String,
    description: Option<String>,
    target: PromotionTargetPayload,
    multiplier: PromotionMultiplier,
    starts_at: Option<i64>,
    ends_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatePromotionRequest {
    expected_revision: i64,
    name: String,
    description: Option<String>,
    multiplier: PromotionMultiplier,
    starts_at: i64,
    ends_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PromotionRevisionRequest {
    expected_revision: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "scope", rename_all = "SCREAMING_SNAKE_CASE")]
enum PromotionTargetSummary {
    Provider {
        provider_id: i64,
        target_exists: bool,
        provider_key: Option<String>,
        provider_name: Option<String>,
    },
    Model {
        model_id: i64,
        target_exists: bool,
        model_name: Option<String>,
        provider_id: Option<i64>,
        provider_key: Option<String>,
        provider_name: Option<String>,
    },
}

#[derive(Debug, Serialize)]
struct PromotionDetailResponse {
    #[serde(flatten)]
    detail: PromotionDetail,
    target_summary: PromotionTargetSummary,
}

#[derive(Debug, Serialize)]
struct PromotionListResponse {
    page: i64,
    page_size: i64,
    total: i64,
    items: Vec<PromotionDetailResponse>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum PromotionOverrideReason {
    NoEffectivePromotion,
    ProviderOnly,
    ModelOnly,
    ModelOverridesProvider,
}

#[derive(Debug, Serialize)]
struct EffectivePromotionResponse {
    provider_id: i64,
    model_id: i64,
    pricing_at: i64,
    provider_candidate: Option<PromotionSnapshot>,
    model_candidate: Option<PromotionSnapshot>,
    winner_scope: Option<CatalogPromotionWinnerScope>,
    winner: Option<PromotionSnapshot>,
    override_reason: PromotionOverrideReason,
}

struct ParsedListQuery {
    page: i64,
    page_size: i64,
    command: ListPromotionsCommand,
}

#[derive(Clone, Copy)]
struct EffectiveQuery {
    provider_id: i64,
    model_id: i64,
    pricing_at: i64,
}

fn set_once<T>(slot: &mut Option<T>, value: T, name: &str) -> Result<(), PromotionHttpError> {
    if slot.replace(value).is_some() {
        return Err(PromotionHttpError::validation(format!(
            "query parameter `{name}` may only appear once"
        )));
    }
    Ok(())
}

fn parse_positive_i64(value: &str, name: &str) -> Result<i64, PromotionHttpError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| PromotionHttpError::validation(format!("{name} must be positive")))
}

fn parse_timestamp(value: &str, name: &str) -> Result<i64, PromotionHttpError> {
    let timestamp = value
        .parse::<i64>()
        .map_err(|_| PromotionHttpError::validation(format!("invalid {name}")))?;
    if timestamp < 0 || DateTime::<Utc>::from_timestamp_millis(timestamp).is_none() {
        return Err(PromotionHttpError::validation(format!("invalid {name}")));
    }
    Ok(timestamp)
}

fn validate_revision(value: i64) -> Result<i64, PromotionHttpError> {
    if value < 0 {
        return Err(PromotionHttpError::validation(
            "expected_revision must be non-negative",
        ));
    }
    Ok(value)
}

fn parse_scope(value: &str) -> Result<PromotionScope, PromotionHttpError> {
    match value {
        "PROVIDER" => Ok(PromotionScope::Provider),
        "MODEL" => Ok(PromotionScope::Model),
        _ => Err(PromotionHttpError::validation("invalid scope")),
    }
}

fn parse_phase(value: &str) -> Result<PromotionPhase, PromotionHttpError> {
    match value {
        "FUTURE" => Ok(PromotionPhase::Future),
        "CURRENT" => Ok(PromotionPhase::Current),
        "HISTORICAL" => Ok(PromotionPhase::Historical),
        "CANCELLED" => Ok(PromotionPhase::Cancelled),
        _ => Err(PromotionHttpError::validation("invalid phase")),
    }
}

fn parse_list_query(raw_query: Option<&str>) -> Result<ParsedListQuery, PromotionHttpError> {
    let mut scope = None;
    let mut target_id = None;
    let mut phase = None;
    let mut active_at = None;
    let mut page = None;
    let mut page_size = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        let value = value.into_owned();
        match key.as_ref() {
            "scope" => set_once(&mut scope, parse_scope(&value)?, "scope")?,
            "target_id" => set_once(
                &mut target_id,
                parse_positive_i64(&value, "target_id")?,
                "target_id",
            )?,
            "phase" => set_once(&mut phase, parse_phase(&value)?, "phase")?,
            "active_at" => set_once(
                &mut active_at,
                parse_timestamp(&value, "active_at")?,
                "active_at",
            )?,
            "page" => set_once(&mut page, parse_positive_i64(&value, "page")?, "page")?,
            "page_size" => set_once(
                &mut page_size,
                parse_positive_i64(&value, "page_size")?,
                "page_size",
            )?,
            _ => {
                return Err(PromotionHttpError::validation(format!(
                    "unknown list query parameter `{key}`"
                )));
            }
        }
    }
    if target_id.is_some() && scope.is_none() {
        return Err(PromotionHttpError::validation(
            "scope is required when target_id is present",
        ));
    }
    let target = match (scope, target_id) {
        (Some(PromotionScope::Provider), Some(id)) => Some(
            PromotionTarget::provider(id)
                .map_err(|error| PromotionHttpError::validation(error.to_string()))?,
        ),
        (Some(PromotionScope::Model), Some(id)) => Some(
            PromotionTarget::model(id)
                .map_err(|error| PromotionHttpError::validation(error.to_string()))?,
        ),
        _ => None,
    };
    let page = page.unwrap_or(1);
    let page_size = page_size.unwrap_or(20);
    if page_size > 100 {
        return Err(PromotionHttpError::validation(
            "page_size must be between 1 and 100",
        ));
    }
    let offset = page
        .checked_sub(1)
        .and_then(|page| page.checked_mul(page_size))
        .ok_or_else(|| PromotionHttpError::validation("page offset is out of range"))?;
    Ok(ParsedListQuery {
        page,
        page_size,
        command: ListPromotionsCommand {
            scope,
            target,
            phase,
            active_at,
            offset,
            limit: page_size,
        },
    })
}

fn parse_effective_query(raw_query: Option<&str>) -> Result<EffectiveQuery, PromotionHttpError> {
    let mut provider_id = None;
    let mut model_id = None;
    let mut pricing_at = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        let value = value.into_owned();
        match key.as_ref() {
            "provider_id" => set_once(
                &mut provider_id,
                parse_positive_i64(&value, "provider_id")?,
                "provider_id",
            )?,
            "model_id" => set_once(
                &mut model_id,
                parse_positive_i64(&value, "model_id")?,
                "model_id",
            )?,
            "pricing_at" => set_once(
                &mut pricing_at,
                parse_timestamp(&value, "pricing_at")?,
                "pricing_at",
            )?,
            _ => {
                return Err(PromotionHttpError::validation(format!(
                    "unknown effective query parameter `{key}`"
                )));
            }
        }
    }
    Ok(EffectiveQuery {
        provider_id: provider_id
            .ok_or_else(|| PromotionHttpError::validation("provider_id is required"))?,
        model_id: model_id.ok_or_else(|| PromotionHttpError::validation("model_id is required"))?,
        pricing_at: pricing_at
            .ok_or_else(|| PromotionHttpError::validation("pricing_at is required"))?,
    })
}

async fn target_summary(
    app_state: &AppState,
    target: PromotionTarget,
) -> Result<PromotionTargetSummary, PromotionHttpError> {
    match target {
        PromotionTarget::Provider { provider_id } => {
            let provider = app_state
                .catalog
                .get_provider_by_id(provider_id)
                .await
                .map_err(|_| PromotionHttpError::internal())?;
            Ok(PromotionTargetSummary::Provider {
                provider_id,
                target_exists: provider.is_some(),
                provider_key: provider.as_ref().map(|value| value.provider_key.clone()),
                provider_name: provider.as_ref().map(|value| value.name.clone()),
            })
        }
        PromotionTarget::Model { model_id } => {
            let model = app_state
                .catalog
                .get_model_by_id(model_id)
                .await
                .map_err(|_| PromotionHttpError::internal())?;
            let provider = if let Some(model) = &model {
                app_state
                    .catalog
                    .get_provider_by_id(model.provider_id)
                    .await
                    .map_err(|_| PromotionHttpError::internal())?
            } else {
                None
            };
            Ok(PromotionTargetSummary::Model {
                model_id,
                target_exists: model.is_some(),
                model_name: model.as_ref().map(|value| value.model_name.clone()),
                provider_id: model.as_ref().map(|value| value.provider_id),
                provider_key: provider.as_ref().map(|value| value.provider_key.clone()),
                provider_name: provider.as_ref().map(|value| value.name.clone()),
            })
        }
    }
}

async fn detail_response(
    app_state: &AppState,
    detail: PromotionDetail,
) -> Result<PromotionDetailResponse, PromotionHttpError> {
    let target_summary = target_summary(app_state, detail.target).await?;
    Ok(PromotionDetailResponse {
        detail,
        target_summary,
    })
}

fn list_detail_responses(
    items: Vec<PromotionDetail>,
    catalog: &CacheModelsCatalog,
) -> Vec<PromotionDetailResponse> {
    let providers = catalog
        .providers
        .iter()
        .map(|provider| (provider.id, provider))
        .collect::<HashMap<_, _>>();
    let models = catalog
        .models
        .iter()
        .map(|model| (model.id, model))
        .collect::<HashMap<_, _>>();
    items
        .into_iter()
        .map(|detail| {
            let target_summary = match detail.target {
                PromotionTarget::Provider { provider_id } => {
                    let provider = providers.get(&provider_id).copied();
                    PromotionTargetSummary::Provider {
                        provider_id,
                        target_exists: provider.is_some(),
                        provider_key: provider.map(|value| value.provider_key.clone()),
                        provider_name: provider.map(|value| value.name.clone()),
                    }
                }
                PromotionTarget::Model { model_id } => {
                    let model = models.get(&model_id).copied();
                    let provider =
                        model.and_then(|model| providers.get(&model.provider_id).copied());
                    PromotionTargetSummary::Model {
                        model_id,
                        target_exists: model.is_some(),
                        model_name: model.map(|value| value.model_name.clone()),
                        provider_id: model.map(|value| value.provider_id),
                        provider_key: provider.map(|value| value.provider_key.clone()),
                        provider_name: provider.map(|value| value.name.clone()),
                    }
                }
            };
            PromotionDetailResponse {
                detail,
                target_summary,
            }
        })
        .collect()
}

async fn list_promotions(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<PromotionListResponse>, PromotionHttpError> {
    let query = parse_list_query(raw_query.as_deref())?;
    let PromotionListPage { total, items } = app_state
        .admin
        .promotion
        .list(query.command)
        .await
        .map_err(PromotionHttpError::from)?;
    let catalog = app_state
        .catalog
        .get_models_catalog()
        .await
        .map_err(|_| PromotionHttpError::internal())?;
    let responses = list_detail_responses(items, &catalog);
    Ok(HttpResult::new(PromotionListResponse {
        page: query.page,
        page_size: query.page_size,
        total,
        items: responses,
    }))
}

async fn create_promotion(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreatePromotionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailResponse>, PromotionHttpError> {
    let request = json_payload(payload)?;
    let detail = app_state
        .admin
        .promotion
        .create(CreatePromotionCommand {
            name: request.name,
            description: request.description,
            target: request.target.try_into()?,
            multiplier: request.multiplier,
            starts_at: request.starts_at,
            ends_at: request.ends_at,
        })
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(detail_response(&app_state, detail).await?))
}

async fn get_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<HttpResult<PromotionDetailResponse>, PromotionHttpError> {
    let id = parse_positive_i64(&id, "promotion_id")?;
    let detail = app_state
        .admin
        .promotion
        .detail(id)
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(detail_response(&app_state, detail).await?))
}

async fn update_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<UpdatePromotionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailResponse>, PromotionHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "promotion_id")?;
    let expected_revision = validate_revision(request.expected_revision)?;
    let detail = app_state
        .admin
        .promotion
        .update(UpdatePromotionCommand {
            promotion_id: id,
            expected_revision,
            name: request.name,
            description: request.description,
            multiplier: request.multiplier,
            starts_at: request.starts_at,
            ends_at: request.ends_at,
        })
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(detail_response(&app_state, detail).await?))
}

async fn cancel_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<PromotionRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailResponse>, PromotionHttpError> {
    lifecycle_promotion(app_state, id, payload, false).await
}

async fn terminate_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<PromotionRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailResponse>, PromotionHttpError> {
    lifecycle_promotion(app_state, id, payload, true).await
}

async fn lifecycle_promotion(
    app_state: Arc<AppState>,
    id: String,
    payload: Result<Json<PromotionRevisionRequest>, JsonRejection>,
    terminate: bool,
) -> Result<HttpResult<PromotionDetailResponse>, PromotionHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "promotion_id")?;
    let command = PromotionLifecycleCommand {
        promotion_id: id,
        expected_revision: validate_revision(request.expected_revision)?,
    };
    let detail = if terminate {
        app_state.admin.promotion.terminate(command).await
    } else {
        app_state.admin.promotion.cancel(command).await
    }
    .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(detail_response(&app_state, detail).await?))
}

async fn effective_promotion(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<EffectivePromotionResponse>, PromotionHttpError> {
    let query = parse_effective_query(raw_query.as_deref())?;
    let provider = app_state
        .catalog
        .get_provider_by_id(query.provider_id)
        .await
        .map_err(|_| PromotionHttpError::internal())?
        .ok_or_else(|| {
            PromotionHttpError::not_found(format!("Provider {} was not found", query.provider_id))
        })?;
    let model = app_state
        .catalog
        .get_model_by_id(query.model_id)
        .await
        .map_err(|_| PromotionHttpError::internal())?
        .ok_or_else(|| {
            PromotionHttpError::not_found(format!("Model {} was not found", query.model_id))
        })?;
    if model.provider_id != provider.id {
        return Err(PromotionHttpError::validation(
            "model_id does not belong to provider_id",
        ));
    }
    let EffectivePromotionSelection {
        provider_candidate,
        model_candidate,
        winner_scope,
        winner,
    } = app_state
        .admin
        .promotion
        .effective(query.provider_id, query.model_id, query.pricing_at)
        .await
        .map_err(PromotionHttpError::from)?;
    let override_reason = match (&provider_candidate, &model_candidate) {
        (None, None) => PromotionOverrideReason::NoEffectivePromotion,
        (Some(_), None) => PromotionOverrideReason::ProviderOnly,
        (None, Some(_)) => PromotionOverrideReason::ModelOnly,
        (Some(_), Some(_)) => PromotionOverrideReason::ModelOverridesProvider,
    };
    Ok(HttpResult::new(EffectivePromotionResponse {
        provider_id: query.provider_id,
        model_id: query.model_id,
        pricing_at: query.pricing_at,
        provider_candidate,
        model_candidate,
        winner_scope,
        winner,
        override_reason,
    }))
}

pub fn create_promotion_router() -> StateRouter {
    create_state_router().nest(
        "/promotion",
        create_state_router()
            .route("/list", get(list_promotions))
            .route("/effective", get(effective_promotion))
            .route("/", post(create_promotion))
            .route("/{id}", get(get_promotion).put(update_promotion))
            .route("/{id}/cancel", post(cancel_promotion))
            .route("/{id}/terminate", post(terminate_promotion))
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{
        cost::promotion::{PromotionMultiplier, PromotionPhase, PromotionTarget},
        database::TestDatabase,
        schema::enum_def::{ModelKind, ProviderApiKeyMode},
        service::{
            admin::promotion::{PromotionCapabilities, PromotionDetail},
            app_state::{AppState, create_test_app_state},
            cache::types::{CacheModel, CacheModelsCatalog, CacheProvider},
        },
    };

    use super::{
        PromotionTargetSummary, create_promotion_router, list_detail_responses,
        parse_effective_query, parse_list_query,
    };

    async fn fixture(name: &str) -> (TestDatabase, Arc<AppState>) {
        let database = TestDatabase::new_sqlite_default(name).await;
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES
                    (95101, 'promotion-provider', 'Promotion Provider', 'QUEUE', 1, 1, 1),
                    (95102, 'other-provider', 'Other Provider', 'QUEUE', 1, 1, 1);
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES
                    (95201, 95101, 'promotion-model', NULL, 'CHAT', 'INHERIT_ALL', 1, 1, 1),
                    (95202, 95102, 'other-model', NULL, 'CHAT', 'INHERIT_ALL', 1, 1, 1);",
            )
            .await
            .unwrap();
        let app_state = create_test_app_state(database.clone()).await;
        (database, app_state)
    }

    async fn send(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let body = body
            .map(|body| Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap_or_else(Body::empty);
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        let response = create_promotion_router()
            .with_state(Arc::clone(app_state))
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            panic!(
                "expected JSON response with status {status}, received {}",
                String::from_utf8_lossy(&bytes)
            )
        });
        (status, body)
    }

    fn create_request(target: Value, starts_at: Option<i64>, ends_at: Option<i64>) -> Value {
        json!({
            "name": "Operator promotion",
            "description": "controlled discount",
            "target": target,
            "multiplier": "0.8",
            "starts_at": starts_at,
            "ends_at": ends_at
        })
    }

    fn promotion_detail(id: i64, target: PromotionTarget) -> PromotionDetail {
        PromotionDetail {
            id,
            name: format!("Promotion {id}"),
            description: None,
            target,
            multiplier: PromotionMultiplier::from_ppm(800_000).unwrap(),
            starts_at: 1,
            ends_at: None,
            revision: 0,
            cancelled_at: None,
            terminated_at: None,
            created_at: 1,
            updated_at: 1,
            phase_evaluated_at: 1,
            phase: PromotionPhase::Current,
            capabilities: PromotionCapabilities {
                can_update: false,
                can_cancel: false,
                can_terminate: true,
            },
        }
    }

    #[test]
    fn promotion_list_projects_duplicate_and_expired_targets_from_one_catalog_snapshot() {
        let catalog = CacheModelsCatalog {
            providers: vec![CacheProvider {
                id: 10,
                provider_key: "provider-key".to_string(),
                name: "Provider Name".to_string(),
                provider_api_key_mode: ProviderApiKeyMode::Queue,
                is_enabled: true,
                upstream_sources: vec![],
            }],
            models: vec![CacheModel {
                id: 20,
                provider_id: 10,
                model_name: "model-name".to_string(),
                real_model_name: None,
                model_kind: ModelKind::Chat,
                billing_mode: crate::schema::enum_def::BillingMode::Metered,
                source_selection_mode: "INHERIT_ALL".to_string(),
                source_bindings: vec![],
                rate_card_binding: None,
                is_enabled: true,
            }],
            request_patch_variants: vec![],
        };
        let responses = list_detail_responses(
            vec![
                promotion_detail(1, PromotionTarget::model(20).unwrap()),
                promotion_detail(2, PromotionTarget::model(20).unwrap()),
                promotion_detail(3, PromotionTarget::provider(99).unwrap()),
                promotion_detail(4, PromotionTarget::model(98).unwrap()),
            ],
            &catalog,
        );

        for response in &responses[..2] {
            match &response.target_summary {
                PromotionTargetSummary::Model {
                    target_exists,
                    model_name,
                    provider_key,
                    ..
                } => {
                    assert!(*target_exists);
                    assert_eq!(model_name.as_deref(), Some("model-name"));
                    assert_eq!(provider_key.as_deref(), Some("provider-key"));
                }
                _ => panic!("model Promotion must retain its Model summary"),
            }
        }
        match &responses[2].target_summary {
            PromotionTargetSummary::Provider { target_exists, .. } => assert!(!target_exists),
            _ => panic!("expired Provider target must retain Provider scope"),
        }
        match &responses[3].target_summary {
            PromotionTargetSummary::Model { target_exists, .. } => assert!(!target_exists),
            _ => panic!("expired Model target must retain Model scope"),
        }
    }

    #[tokio::test]
    async fn promotion_controller_lifecycle_list_and_effective_contract_are_operable() {
        let (database, app_state) = fixture("promotion-controller-lifecycle.sqlite").await;
        let now = chrono::Utc::now().timestamp_millis();
        let starts_at = now + 60_000;
        let ends_at = now + 180_000;
        let (status, created) = send(
            &app_state,
            Method::POST,
            "/promotion",
            Some(create_request(
                json!({"scope": "PROVIDER", "provider_id": 95101}),
                Some(starts_at),
                Some(ends_at),
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected create: {created}");
        let promotion_id = created["data"]["id"].as_i64().unwrap();
        assert_eq!(created["data"]["multiplier"], "0.8");
        assert_eq!(created["data"]["starts_at"], starts_at);
        assert_eq!(created["data"]["phase"], "FUTURE");
        assert_eq!(created["data"]["capabilities"]["can_update"], true);
        assert_eq!(created["data"]["target_summary"]["scope"], "PROVIDER");
        assert_eq!(
            created["data"]["target_summary"]["provider_key"],
            "promotion-provider"
        );
        assert!(created["data"]["phase_evaluated_at"].as_i64().unwrap() >= now);

        let (status, updated) = send(
            &app_state,
            Method::PUT,
            &format!("/promotion/{promotion_id}"),
            Some(json!({
                "expected_revision": 0,
                "name": "Updated promotion",
                "description": null,
                "multiplier": "0.75",
                "starts_at": starts_at + 10_000,
                "ends_at": ends_at + 10_000
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected update: {updated}");
        assert_eq!(updated["data"]["revision"], 1);
        assert_eq!(updated["data"]["multiplier"], "0.75");

        let (status, page) = send(
            &app_state,
            Method::GET,
            "/promotion/list?scope=PROVIDER&target_id=95101&phase=FUTURE&page=1&page_size=100",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected list: {page}");
        assert_eq!(page["data"]["page"], 1);
        assert_eq!(page["data"]["page_size"], 100);
        assert_eq!(page["data"]["total"], 1);
        assert_eq!(page["data"]["items"][0]["id"], promotion_id);

        let (status, cancelled) = send(
            &app_state,
            Method::POST,
            &format!("/promotion/{promotion_id}/cancel"),
            Some(json!({"expected_revision": 1})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected cancel: {cancelled}");
        assert_eq!(cancelled["data"]["revision"], 2);
        assert_eq!(cancelled["data"]["phase"], "CANCELLED");
        assert_eq!(cancelled["data"]["capabilities"]["can_cancel"], false);

        let (status, provider_current) = send(
            &app_state,
            Method::POST,
            "/promotion",
            Some(create_request(
                json!({"scope": "PROVIDER", "provider_id": 95101}),
                None,
                None,
            )),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected provider current: {provider_current}"
        );
        let provider_promotion_id = provider_current["data"]["id"].as_i64().unwrap();
        let (status, model_current) = send(
            &app_state,
            Method::POST,
            "/promotion",
            Some(create_request(
                json!({"scope": "MODEL", "model_id": 95201}),
                None,
                None,
            )),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected model current: {model_current}"
        );
        let model_promotion_id = model_current["data"]["id"].as_i64().unwrap();
        let pricing_at = chrono::Utc::now().timestamp_millis();
        let (status, effective) = send(
            &app_state,
            Method::GET,
            &format!(
                "/promotion/effective?provider_id=95101&model_id=95201&pricing_at={pricing_at}"
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected effective: {effective}");
        assert_eq!(effective["data"]["pricing_at"], pricing_at);
        assert_eq!(
            effective["data"]["provider_candidate"]["id"],
            provider_promotion_id
        );
        assert_eq!(
            effective["data"]["model_candidate"]["id"],
            model_promotion_id
        );
        assert_eq!(effective["data"]["winner_scope"], "MODEL");
        assert_eq!(effective["data"]["winner"]["id"], model_promotion_id);
        assert_eq!(
            effective["data"]["override_reason"],
            "MODEL_OVERRIDES_PROVIDER"
        );

        let (status, ordered) = send(
            &app_state,
            Method::GET,
            "/promotion/list?page=1&page_size=100",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ordered["data"]["total"], 3);
        assert_eq!(ordered["data"]["items"][0]["id"], model_promotion_id);
        assert_eq!(ordered["data"]["items"][1]["id"], provider_promotion_id);

        let (status, models) = send(
            &app_state,
            Method::GET,
            "/promotion/list?scope=MODEL&page=1&page_size=100",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(models["data"]["total"], 1);
        assert_eq!(models["data"]["items"][0]["id"], model_promotion_id);

        let (status, active) = send(
            &app_state,
            Method::GET,
            &format!("/promotion/list?active_at={pricing_at}&page=1&page_size=100"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(active["data"]["total"], 2);

        database
            .execute_sqlite_batch(format!(
                "UPDATE promotion SET starts_at = 1 WHERE id = {model_promotion_id};"
            ))
            .await
            .unwrap();
        let (status, terminated) = send(
            &app_state,
            Method::POST,
            &format!("/promotion/{model_promotion_id}/terminate"),
            Some(json!({"expected_revision": 0})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected terminate: {terminated}");
        assert_eq!(terminated["data"]["phase"], "HISTORICAL");
        assert!(terminated["data"]["terminated_at"].as_i64().is_some());
    }

    #[tokio::test]
    async fn promotion_controller_maps_validation_not_found_revision_and_state_conflicts() {
        let (database, app_state) = fixture("promotion-controller-errors.sqlite").await;
        let now = chrono::Utc::now().timestamp_millis();
        let future = now + 120_000;
        for (method, uri, body, expected_status, expected_code) in [
            (
                Method::POST,
                "/promotion".to_string(),
                Some(json!({
                    "name": "bad multiplier",
                    "description": null,
                    "target": {"scope": "PROVIDER", "provider_id": 95101},
                    "multiplier": 0.8,
                    "starts_at": future,
                    "ends_at": null
                })),
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::POST,
                "/promotion".to_string(),
                Some(json!({
                    "name": "unknown field",
                    "description": null,
                    "target": {"scope": "PROVIDER", "provider_id": 95101},
                    "multiplier": "0.8",
                    "starts_at": future,
                    "ends_at": null,
                    "manual_amount_override": 1
                })),
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::POST,
                "/promotion".to_string(),
                Some(create_request(
                    json!({"scope": "SOURCE", "source_id": 1}),
                    Some(future),
                    None,
                )),
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::POST,
                "/promotion".to_string(),
                Some(create_request(
                    json!({"scope": "PROVIDER", "provider_id": 95101}),
                    Some(-1),
                    None,
                )),
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::GET,
                "/promotion/list?scope=SOURCE".to_string(),
                None,
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::GET,
                "/promotion/list?active_at=-1".to_string(),
                None,
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::GET,
                "/promotion/list?page_size=101".to_string(),
                None,
                StatusCode::BAD_REQUEST,
                1510,
            ),
            (
                Method::GET,
                "/promotion/999999".to_string(),
                None,
                StatusCode::NOT_FOUND,
                1511,
            ),
            (
                Method::GET,
                format!("/promotion/effective?provider_id=95101&model_id=95202&pricing_at={now}"),
                None,
                StatusCode::BAD_REQUEST,
                1510,
            ),
        ] {
            let (status, response) = send(&app_state, method, &uri, body).await;
            assert_eq!(
                status, expected_status,
                "unexpected response for {uri}: {response}"
            );
            assert_eq!(response["code"], expected_code, "unexpected code for {uri}");
        }

        let (status, first) = send(
            &app_state,
            Method::POST,
            "/promotion",
            Some(create_request(
                json!({"scope": "PROVIDER", "provider_id": 95101}),
                Some(future),
                Some(future + 60_000),
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected first create: {first}");
        let id = first["data"]["id"].as_i64().unwrap();

        let (status, overlap) = send(
            &app_state,
            Method::POST,
            "/promotion",
            Some(create_request(
                json!({"scope": "PROVIDER", "provider_id": 95101}),
                Some(future + 1),
                Some(future + 30_000),
            )),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "unexpected overlap: {overlap}"
        );
        assert_eq!(overlap["code"], 1513);

        let (status, stale) = send(
            &app_state,
            Method::PUT,
            &format!("/promotion/{id}"),
            Some(json!({
                "expected_revision": 99,
                "name": "stale",
                "description": null,
                "multiplier": "0.7",
                "starts_at": future,
                "ends_at": future + 60_000
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "unexpected stale: {stale}");
        assert_eq!(stale["code"], 1512);

        let (status, state) = send(
            &app_state,
            Method::POST,
            &format!("/promotion/{id}/terminate"),
            Some(json!({"expected_revision": 0})),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "unexpected state conflict: {state}"
        );
        assert_eq!(state["code"], 1513);

        let malformed = create_promotion_router()
            .with_state(Arc::clone(&app_state))
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/promotion")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
        let malformed = to_bytes(malformed.into_body(), usize::MAX).await.unwrap();
        let malformed: Value = serde_json::from_slice(&malformed).unwrap();
        assert_eq!(malformed["code"], 1510);

        database
            .execute_sqlite_batch("ALTER TABLE promotion RENAME TO promotion_unavailable;")
            .await
            .unwrap();
        let (status, internal) = send(&app_state, Method::GET, "/promotion/list", None).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(internal["code"], 1100);
        assert_eq!(internal["msg"], "Promotion operation failed");
        assert_eq!(internal.as_object().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn promotion_router_rejects_delete_bulk_and_source_scope_routes() {
        let (_database, app_state) = fixture("promotion-controller-negative-routes.sqlite").await;
        for (method, uri) in [
            (Method::DELETE, "/promotion/1"),
            (Method::POST, "/promotion/bulk"),
            (Method::GET, "/promotion/source/1"),
            (Method::POST, "/promotion/source/1"),
        ] {
            let request = Request::builder()
                .method(method.clone())
                .uri(uri)
                .body(Body::empty())
                .unwrap();
            let response = create_promotion_router()
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
        }
    }

    #[test]
    fn promotion_query_parsers_are_strict_and_complete() {
        assert!(parse_list_query(Some("scope=PROVIDER&target_id=1")).is_ok());
        assert!(parse_list_query(Some("scope=MODEL")).is_ok());
        assert!(parse_list_query(Some("target_id=1")).is_err());
        assert!(parse_list_query(Some("scope=MODEL&scope=MODEL")).is_err());
        assert!(parse_list_query(Some("unknown=1")).is_err());
        assert!(parse_effective_query(Some("provider_id=1&model_id=2&pricing_at=0")).is_ok());
        assert!(parse_effective_query(Some("provider_id=1&model_id=2")).is_err());
        assert!(parse_effective_query(Some("provider_id=1&model_id=2&pricing_at=0&x=1")).is_err());
    }

    #[test]
    fn manager_promotion_openapi_matches_routes_dtos_and_error_contracts() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-promotion.openapi.yaml"
        ))
        .expect("manager Promotion OpenAPI should parse");
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.1"));
        assert_eq!(
            document["x-cyder-default-cache-control"].as_str(),
            Some("no-store")
        );
        let expected_operations: [(&str, &str, &[u64]); 7] = [
            ("/ai/manager/api/promotion/list", "get", &[1510]),
            ("/ai/manager/api/promotion", "post", &[1510, 1511, 1513]),
            ("/ai/manager/api/promotion/{id}", "get", &[1510, 1511]),
            (
                "/ai/manager/api/promotion/{id}",
                "put",
                &[1510, 1511, 1512, 1513],
            ),
            (
                "/ai/manager/api/promotion/{id}/cancel",
                "post",
                &[1510, 1511, 1512, 1513],
            ),
            (
                "/ai/manager/api/promotion/{id}/terminate",
                "post",
                &[1510, 1511, 1512, 1513],
            ),
            ("/ai/manager/api/promotion/effective", "get", &[1510, 1511]),
        ];
        let operation_count = document["paths"]
            .as_mapping()
            .unwrap()
            .values()
            .map(|path| {
                path.as_mapping()
                    .unwrap()
                    .keys()
                    .filter_map(serde_yaml::Value::as_str)
                    .filter(|method| matches!(*method, "get" | "post" | "put" | "delete"))
                    .count()
            })
            .sum::<usize>();
        assert_eq!(operation_count, expected_operations.len());

        for (path, method, expected_domain_codes) in expected_operations {
            let operation = &document["paths"][path][method];
            assert!(operation.is_mapping(), "missing {method} {path}");
            let codes = operation["x-cyder-error-codes"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_u64)
                .collect::<Vec<_>>();
            let domain_codes = codes
                .iter()
                .copied()
                .filter(|code| *code >= 1510)
                .collect::<Vec<_>>();
            assert_eq!(domain_codes, expected_domain_codes, "{method} {path}");
            assert!(codes.contains(&1431), "{method} {path} must document auth");
            for status in ["200", "401", "500", "503"] {
                assert!(operation["responses"][status].is_mapping());
            }
            let success_ref = operation["responses"]["200"]["$ref"].as_str().unwrap();
            let response_name = success_ref.rsplit('/').next().unwrap();
            assert_eq!(
                document["components"]["responses"][response_name]["headers"]
                    ["Cache-Control"]["$ref"]
                    .as_str(),
                Some("#/components/headers/NoStore")
            );
        }
        assert_eq!(
            document["components"]["schemas"]["PromotionTarget"]["discriminator"]["propertyName"]
                .as_str(),
            Some("scope")
        );
        assert_eq!(
            document["components"]["schemas"]["PromotionTargetSummary"]["discriminator"]
                ["propertyName"]
                .as_str(),
            Some("scope")
        );
        assert_eq!(
            document["components"]["schemas"]["PromotionMultiplier"]["type"].as_str(),
            Some("string")
        );
        assert!(document["paths"]["/ai/manager/api/promotion/{id}"]["delete"].is_null());
        assert!(document["paths"]["/ai/manager/api/promotion/bulk"].is_null());
        assert!(document["paths"]["/ai/manager/api/promotion/source/{id}"].is_null());
    }
}
