use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use {
    crate::service::{
        admin::promotion::{
            CreatePromotionCommand, EffectivePromotionSelection, ListPromotionsCommand,
            PromotionAdminConflictKind, PromotionAdminError, PromotionAdminFailure,
            PromotionDetailView, PromotionLifecycleCommand, PromotionListViewPage,
            UpdatePromotionCommand,
        },
        app_state::{AppState, StateRouter, create_state_router},
        catalog::CatalogPromotionWinnerScope,
    },
    crate::utils::HttpResult,
    cyder_domain::cost::promotion::{
        PromotionMultiplier, PromotionPhase, PromotionScope, PromotionSnapshot, PromotionTarget,
    },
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
        match error.into_failure() {
            PromotionAdminFailure::Validation(message) => Self::validation(message),
            PromotionAdminFailure::NotFound(message) => Self::not_found(message),
            PromotionAdminFailure::Conflict { kind, message } => Self::conflict(
                match kind {
                    PromotionAdminConflictKind::Revision => 1512,
                    PromotionAdminConflictKind::Timeline => 1513,
                },
                message,
            ),
            PromotionAdminFailure::Internal => Self::internal(),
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

#[derive(Debug, Serialize)]
struct PromotionListResponse {
    page: i64,
    page_size: i64,
    total: i64,
    items: Vec<PromotionDetailView>,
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

async fn list_promotions(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<PromotionListResponse>, PromotionHttpError> {
    let query = parse_list_query(raw_query.as_deref())?;
    let PromotionListViewPage { total, items } = app_state
        .admin()
        .promotion
        .list_views(query.command)
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(PromotionListResponse {
        page: query.page,
        page_size: query.page_size,
        total,
        items,
    }))
}

async fn create_promotion(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreatePromotionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailView>, PromotionHttpError> {
    let request = json_payload(payload)?;
    let detail = app_state
        .admin()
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
    let view = app_state
        .admin()
        .promotion
        .enrich_detail(detail)
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(view))
}

async fn get_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<HttpResult<PromotionDetailView>, PromotionHttpError> {
    let id = parse_positive_i64(&id, "promotion_id")?;
    let detail = app_state
        .admin()
        .promotion
        .detail(id)
        .await
        .map_err(PromotionHttpError::from)?;
    let view = app_state
        .admin()
        .promotion
        .enrich_detail(detail)
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(view))
}

async fn update_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<UpdatePromotionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailView>, PromotionHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "promotion_id")?;
    let expected_revision = validate_revision(request.expected_revision)?;
    let detail = app_state
        .admin()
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
    let view = app_state
        .admin()
        .promotion
        .enrich_detail(detail)
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(view))
}

async fn cancel_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<PromotionRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailView>, PromotionHttpError> {
    lifecycle_promotion(app_state, id, payload, false).await
}

async fn terminate_promotion(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<PromotionRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<PromotionDetailView>, PromotionHttpError> {
    lifecycle_promotion(app_state, id, payload, true).await
}

async fn lifecycle_promotion(
    app_state: Arc<AppState>,
    id: String,
    payload: Result<Json<PromotionRevisionRequest>, JsonRejection>,
    terminate: bool,
) -> Result<HttpResult<PromotionDetailView>, PromotionHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "promotion_id")?;
    let command = PromotionLifecycleCommand {
        promotion_id: id,
        expected_revision: validate_revision(request.expected_revision)?,
    };
    let detail = if terminate {
        app_state.admin().promotion.terminate(command).await
    } else {
        app_state.admin().promotion.cancel(command).await
    }
    .map_err(PromotionHttpError::from)?;
    let view = app_state
        .admin()
        .promotion
        .enrich_detail(detail)
        .await
        .map_err(PromotionHttpError::from)?;
    Ok(HttpResult::new(view))
}

async fn effective_promotion(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<EffectivePromotionResponse>, PromotionHttpError> {
    let query = parse_effective_query(raw_query.as_deref())?;
    let EffectivePromotionSelection {
        provider_candidate,
        model_candidate,
        winner_scope,
        winner,
    } = app_state
        .admin()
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

pub(super) fn create_promotion_router() -> StateRouter {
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
mod tests;
