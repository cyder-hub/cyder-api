use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Json,
    extract::{Path, Query, RawQuery, State, rejection::JsonRejection},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use crate::service::admin::rate_card::{
    CardState, CreateRateCardInput, CreateRateCardVersionInput, CreateRateCardWithVersionInput,
    PreviewRateCardInput, PreviewRateCardSourceInput, PricingPreviewResult, RateCardDetail,
    RateCardListPage, RateCardSummary, RateCardVersionFeature, UpdateRateCardInput,
};
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::utils::HttpResult;
use cyder_domain::cost::rate_card::{PricingPayloadV1, RequestOutcome};
use cyder_domain::enums::ModelKind;
use cyder_domain::usage::UsageMeter;

use super::ManagerApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRateCardRequest {
    name: String,
    description: Option<String>,
    model_kind: ModelKind,
    currency_code: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRateCardWithVersionRequest {
    name: String,
    description: Option<String>,
    model_kind: ModelKind,
    currency_code: String,
    effective_from: i64,
    pricing_schema_version: u32,
    pricing: PricingPayloadV1,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateRateCardRequest {
    expected_revision: i64,
    name: String,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionRequest {
    expected_revision: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateVersionRequest {
    expected_revision: i64,
    effective_from: i64,
    pricing_schema_version: u32,
    pricing: PricingPayloadV1,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelVersionRequest {
    expected_revision: i64,
    cancellation_reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "source",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum PreviewRateCardRequest {
    PersistedVersion {
        rate_card_id: i64,
        version_id: i64,
        #[serde(default)]
        usage: BTreeMap<UsageMeter, Option<i64>>,
        pricing_at: Option<i64>,
        request_outcome: RequestOutcome,
    },
    InlinePricing {
        model_kind: ModelKind,
        currency_code: String,
        pricing_schema_version: u32,
        pricing: PricingPayloadV1,
        #[serde(default)]
        usage: BTreeMap<UsageMeter, Option<i64>>,
        pricing_at: Option<i64>,
        request_outcome: RequestOutcome,
    },
}

#[derive(Debug, Deserialize, Default)]
struct RateCardListQuery {
    name: Option<String>,
    model_kind: Option<ModelKind>,
    currency: Option<String>,
    state: Option<CardState>,
    binding_state: Option<RateCardBindingState>,
    model_id: Option<i64>,
    page: Option<usize>,
    page_size: Option<usize>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RateCardBindingState {
    Bound,
    Unbound,
}

#[derive(Debug, Serialize)]
struct DeleteRateCardResult {
    rate_card_id: i64,
    deleted: bool,
}

fn json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Rate Card payload: {}",
            error.body_text()
        )))
    })
}

async fn list_rate_cards(
    State(app_state): State<Arc<AppState>>,
    Query(query): Query<RateCardListQuery>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RateCardListPage>, ManagerApiError> {
    let version_features = parse_version_features(raw_query.as_deref())?;
    let mut items = app_state.admin().rate_card.list().await?;
    if let Some(name) = query.name.as_deref() {
        let name = name.trim().to_lowercase();
        items.retain(|item| item.name.to_lowercase().contains(&name));
    }
    if let Some(kind) = query.model_kind {
        items.retain(|item| item.model_kind == kind);
    }
    if let Some(currency) = query.currency.as_deref() {
        items.retain(|item| item.currency_code.eq_ignore_ascii_case(currency.trim()));
    }
    if let Some(state) = query.state {
        items.retain(|item| item.state == state);
    }
    if let Some(binding_state) = query.binding_state {
        items.retain(|item| match binding_state {
            RateCardBindingState::Bound => item.binding_count > 0,
            RateCardBindingState::Unbound => item.binding_count == 0,
        });
    }
    if !version_features.is_empty() {
        items.retain(|item| {
            version_features
                .iter()
                .any(|feature| item.version_features.contains(feature))
        });
    }
    if let Some(model_id) = query.model_id {
        let model =
            cyder_database::model::ModelVersionedRepository::get(&app_state.database(), model_id)
                .await
                .map_err(|error| ManagerApiError::DatabaseFatal(Some(error.to_string())))?;
        items.retain(|item| model.root.current_rate_card_id == Some(item.id));
    }
    paginate(items, query.page, query.page_size).map(HttpResult::new)
}

fn parse_version_features(
    raw_query: Option<&str>,
) -> Result<Vec<RateCardVersionFeature>, ManagerApiError> {
    let pairs = serde_urlencoded::from_str::<Vec<(String, String)>>(raw_query.unwrap_or_default())
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    let mut features = Vec::new();
    for value in pairs
        .into_iter()
        .filter_map(|(key, value)| (key == "version_feature").then_some(value))
    {
        let feature = match value.as_str() {
            "HAS_CURRENT" => RateCardVersionFeature::HasCurrent,
            "HAS_FUTURE" => RateCardVersionFeature::HasFuture,
            "HAS_HISTORY" => RateCardVersionFeature::HasHistory,
            "NO_VERSION" => RateCardVersionFeature::NoVersion,
            _ => {
                return Err(ManagerApiError::ParamInvalid(Some(
                    "invalid version_feature".into(),
                )));
            }
        };
        if !features.contains(&feature) {
            features.push(feature);
        }
    }
    Ok(features)
}

fn paginate(
    items: Vec<RateCardSummary>,
    page: Option<usize>,
    page_size: Option<usize>,
) -> Result<RateCardListPage, ManagerApiError> {
    let page = page.unwrap_or(1);
    let page_size = page_size.unwrap_or(20);
    if page == 0 || !(1..=200).contains(&page_size) {
        return Err(ManagerApiError::ParamInvalid(Some(
            "page must be positive and page_size must be 1..=200".into(),
        )));
    }
    let total = items.len();
    let start = page.saturating_sub(1).saturating_mul(page_size);
    let items = items.into_iter().skip(start).take(page_size).collect();
    Ok(RateCardListPage {
        page,
        page_size,
        total,
        items,
    })
}

async fn create_rate_card(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create(CreateRateCardInput {
                name: request.name,
                description: request.description,
                model_kind: request.model_kind,
                currency_code: request.currency_code,
            })
            .await?,
    ))
}

async fn create_rate_card_with_version(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRateCardWithVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_with_version(CreateRateCardWithVersionInput {
                name: request.name,
                description: request.description,
                model_kind: request.model_kind,
                currency_code: request.currency_code,
                effective_from: request.effective_from,
                pricing_schema_version: request.pricing_schema_version,
                pricing: request.pricing,
            })
            .await?,
    ))
}

async fn get_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    Ok(HttpResult::new(app_state.admin().rate_card.get(id).await?))
}

async fn update_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .update(
                id,
                UpdateRateCardInput {
                    expected_revision: request.expected_revision,
                    name: request.name,
                    description: request.description,
                },
            )
            .await?,
    ))
}

async fn archive_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<RevisionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .archive(id, request.expected_revision)
            .await?,
    ))
}

async fn delete_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<RevisionRequest>, JsonRejection>,
) -> Result<HttpResult<DeleteRateCardResult>, ManagerApiError> {
    let request = json(payload)?;
    app_state
        .admin()
        .rate_card
        .delete(id, request.expected_revision)
        .await?;
    Ok(HttpResult::new(DeleteRateCardResult {
        rate_card_id: id,
        deleted: true,
    }))
}

async fn create_version(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<CreateVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_version(
                id,
                CreateRateCardVersionInput {
                    expected_revision: request.expected_revision,
                    effective_from: request.effective_from,
                    pricing_schema_version: request.pricing_schema_version,
                    pricing: request.pricing,
                },
            )
            .await?,
    ))
}

async fn preview_rate_card(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<PreviewRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<PricingPreviewResult>, ManagerApiError> {
    let request = json(payload)?;
    let input = match request {
        PreviewRateCardRequest::PersistedVersion {
            rate_card_id,
            version_id,
            usage,
            pricing_at,
            request_outcome,
        } => PreviewRateCardInput {
            source: PreviewRateCardSourceInput::PersistedVersion {
                rate_card_id,
                version_id,
            },
            usage,
            pricing_at,
            request_outcome,
        },
        PreviewRateCardRequest::InlinePricing {
            model_kind,
            currency_code,
            pricing_schema_version,
            pricing,
            usage,
            pricing_at,
            request_outcome,
        } => PreviewRateCardInput {
            source: PreviewRateCardSourceInput::InlinePricing {
                model_kind,
                currency_code,
                pricing_schema_version,
                pricing,
            },
            usage,
            pricing_at,
            request_outcome,
        },
    };
    Ok(HttpResult::new(
        app_state.admin().rate_card.preview(input).await?,
    ))
}

async fn cancel_version(
    State(app_state): State<Arc<AppState>>,
    Path((id, version_id)): Path<(i64, i64)>,
    payload: Result<Json<CancelVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .cancel_version(
                id,
                version_id,
                request.expected_revision,
                request.cancellation_reason,
            )
            .await?,
    ))
}

pub(super) fn create_rate_card_router() -> StateRouter {
    create_state_router()
        .route("/rate-card/list", get(list_rate_cards))
        .route("/rate-card", post(create_rate_card))
        .route(
            "/rate-card/with-version",
            post(create_rate_card_with_version),
        )
        .route("/rate-card/preview", post(preview_rate_card))
        .route(
            "/rate-card/{id}",
            get(get_rate_card)
                .put(update_rate_card)
                .delete(delete_rate_card),
        )
        .route("/rate-card/{id}/archive", post(archive_rate_card))
        .route("/rate-card/{id}/version", post(create_version))
        .route(
            "/rate-card/{id}/version/{version_id}/cancel",
            post(cancel_version),
        )
}

#[cfg(test)]
mod tests;
