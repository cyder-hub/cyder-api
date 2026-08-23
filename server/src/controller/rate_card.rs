use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Json,
    extract::{Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::{
    cost::rate_card::{
        CardState, ChargeTrigger, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
        PricingPreviewResult, RateCardConfigCandidate, RequestOutcome, TouWindowCandidate,
        VersionState,
    },
    database::{
        rate_card::{RateCardBindingState, RateCardListFilter, RateCardVersionFeature},
        rate_card_lifecycle::{
            RateCardLifecycleError, RateCardMissingTarget, RateCardRevisionTarget,
        },
    },
    schema::enum_def::ModelKind,
    service::{
        admin::rate_card::{
            CancelRateCardVersionCommand, CopyRateCardVersionCommand, CreateRateCardCommand,
            CreateRateCardDraftCommand, PreviewRateCardCommand, RateCardAdminError,
            RateCardCardLifecycleCommand, RateCardDetail, RateCardDraftLifecycleCommand,
            RateCardListPage, RateCardPreviewSourceCommand, RateCardSummary,
            ReplaceRateCardDraftCommand, UpdateRateCardMetadataCommand,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    usage::UsageMeter,
    utils::HttpResult,
};

#[derive(Debug)]
pub(super) struct RateCardHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl RateCardHttpError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1501,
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

    fn not_found(code: usize, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "Rate Card database operation failed".to_string(),
        }
    }
}

impl From<RateCardAdminError> for RateCardHttpError {
    fn from(error: RateCardAdminError) -> Self {
        match error {
            RateCardAdminError::Validation(error) => Self::bad_request(error.to_string()),
            RateCardAdminError::PricingInput(error) => Self::bad_request(error.to_string()),
            RateCardAdminError::InvalidCurrency => {
                Self::bad_request("invalid ISO 4217 currency code")
            }
            RateCardAdminError::DraftRevisionRequired
            | RateCardAdminError::UnexpectedDraftRevision => Self::bad_request(error.to_string()),
            RateCardAdminError::NotFound { target } => {
                if target.starts_with("version:") {
                    Self::not_found(1503, format!("Rate Card {target} was not found"))
                } else {
                    Self::not_found(1502, format!("Rate Card {target} was not found"))
                }
            }
            RateCardAdminError::Database { .. } => Self::internal(),
            RateCardAdminError::Lifecycle(error) => match error {
                RateCardLifecycleError::Validation(error) => Self::bad_request(error.to_string()),
                RateCardLifecycleError::NotFound(target) => match target {
                    RateCardMissingTarget::Card(id) => {
                        Self::not_found(1502, format!("Rate Card {id} was not found"))
                    }
                    RateCardMissingTarget::Version(id) | RateCardMissingTarget::Draft(id) => {
                        Self::not_found(1503, format!("Rate Card Version {id} was not found"))
                    }
                    RateCardMissingTarget::Model(id) => {
                        Self::not_found(1002, format!("Model {id} was not found"))
                    }
                },
                RateCardLifecycleError::NameConflict => {
                    Self::conflict(1504, "Rate Card name is already in use")
                }
                RateCardLifecycleError::RateCardRevisionConflict { target, expected } => {
                    let target = match target {
                        RateCardRevisionTarget::Card(id) => format!("card:{id}"),
                        RateCardRevisionTarget::Draft(id) => format!("draft:{id}"),
                    };
                    Self::conflict(
                        1505,
                        format!("Rate Card revision conflict for {target}, expected {expected}"),
                    )
                }
                RateCardLifecycleError::BindingConflict { .. } => {
                    Self::conflict(1506, error.to_string())
                }
                RateCardLifecycleError::TimelineConflict
                | RateCardLifecycleError::StateConflict { .. } => {
                    Self::conflict(1507, error.to_string())
                }
                RateCardLifecycleError::ModelKindMismatch { .. } => {
                    Self::conflict(1508, error.to_string())
                }
                RateCardLifecycleError::NoEffectiveVersion { .. } => {
                    Self::conflict(1509, error.to_string())
                }
                RateCardLifecycleError::Database { .. }
                | RateCardLifecycleError::Persistence(_) => Self::internal(),
            },
        }
    }
}

impl IntoResponse for RateCardHttpError {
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

pub(super) fn json_payload<T>(
    payload: Result<Json<T>, JsonRejection>,
) -> Result<T, RateCardHttpError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|error| RateCardHttpError::bad_request(format!("invalid JSON body: {error}")))
}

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
struct UpdateRateCardRequest {
    expected_card_revision: i64,
    name: String,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CardRevisionRequest {
    expected_card_revision: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftRevisionRequest {
    expected_card_revision: i64,
    expected_draft_revision: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateDraftRequest {
    source_version_id: i64,
    expected_card_revision: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PriceItemPayload {
    meter: UsageMeter,
    amount_picos: i64,
    pricing_quantity: i64,
    charge_trigger: Option<ChargeTrigger>,
}

impl From<PriceItemPayload> for PriceItemCandidate {
    fn from(value: PriceItemPayload) -> Self {
        Self {
            meter: value.meter,
            amount_picos: value.amount_picos,
            pricing_quantity: value.pricing_quantity,
            charge_trigger: value.charge_trigger,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PriceBandPayload {
    min_total_input_tokens: i64,
    items: Vec<PriceItemPayload>,
}

impl From<PriceBandPayload> for PriceBandCandidate {
    fn from(value: PriceBandPayload) -> Self {
        Self {
            min_total_input_tokens: value.min_total_input_tokens,
            items: value.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TouWindowPayload {
    weekday: i16,
    start_minute: i16,
    end_minute: i16,
    multiplier_ppm: i64,
}

impl From<TouWindowPayload> for TouWindowCandidate {
    fn from(value: TouWindowPayload) -> Self {
        Self {
            weekday: value.weekday,
            start_minute: value.start_minute,
            end_minute: value.end_minute,
            multiplier_ppm: value.multiplier_ppm,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RateCardConfigPayload {
    effective_from: Option<i64>,
    base: Option<PriceBandPayload>,
    #[serde(default)]
    tiers: Vec<PriceBandPayload>,
    #[serde(default)]
    tou_windows: Vec<TouWindowPayload>,
}

impl From<RateCardConfigPayload> for RateCardConfigCandidate {
    fn from(value: RateCardConfigPayload) -> Self {
        Self {
            effective_from: value.effective_from,
            base: value.base.map(Into::into),
            tiers: value.tiers.into_iter().map(Into::into).collect(),
            tou_windows: value.tou_windows.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceDraftRequest {
    expected_draft_revision: i64,
    #[serde(flatten)]
    config: RateCardConfigPayload,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelVersionRequest {
    expected_card_revision: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyRateCardRequest {
    source_version_id: i64,
    expected_source_draft_revision: Option<i64>,
    name: String,
    description: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum PreviewSourceKind {
    PersistedVersion,
    InlineDraft,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum PreviewSourcePayload {
    PersistedVersion,
    InlineDraft,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRateCardRequest {
    source: PreviewSourcePayload,
    version_id: i64,
    expected_draft_revision: Option<i64>,
    rate_card_id: Option<i64>,
    version_number: Option<i64>,
    version_revision: Option<i64>,
    model_kind: Option<ModelKind>,
    currency_code: Option<String>,
    effective_from: Option<i64>,
    base: Option<PriceBandPayload>,
    #[serde(default)]
    tiers: Vec<PriceBandPayload>,
    #[serde(default)]
    tou_windows: Vec<TouWindowPayload>,
    #[serde(default)]
    usage: BTreeMap<UsageMeter, Option<i64>>,
    pricing_at: Option<i64>,
    request_outcome: RequestOutcome,
}

#[derive(Debug, Serialize)]
struct PreviewRateCardResponse {
    source: PreviewSourceKind,
    version_state: VersionState,
    #[serde(flatten)]
    result: PricingPreviewResult,
}

#[derive(Debug, Serialize)]
struct RateCardListResponse {
    page: i64,
    page_size: i64,
    total: i64,
    items: Vec<RateCardSummary>,
}

#[derive(Debug, Serialize)]
struct DeleteRateCardResponse {
    rate_card_id: i64,
    card_revision: i64,
}

struct ParsedListQuery {
    page: i64,
    page_size: i64,
    filter: RateCardListFilter,
}

fn parse_list_query(raw_query: Option<&str>) -> Result<ParsedListQuery, RateCardHttpError> {
    let mut name = None;
    let mut model_kind = None;
    let mut currency = None;
    let mut state = None;
    let mut version_features = Vec::new();
    let mut binding_state = None;
    let mut model_id = None;
    let mut page = None;
    let mut page_size = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        let value = value.into_owned();
        match key.as_ref() {
            "name" => set_once(&mut name, value, "name")?,
            "model_kind" => set_once(&mut model_kind, parse_model_kind(&value)?, "model_kind")?,
            "currency" => set_once(
                &mut currency,
                CurrencyCode::parse(&value)
                    .map_err(|_| RateCardHttpError::bad_request("invalid currency"))?,
                "currency",
            )?,
            "state" => set_once(&mut state, parse_card_state(&value)?, "state")?,
            "version_feature" => version_features.push(parse_version_feature(&value)?),
            "binding_state" => set_once(
                &mut binding_state,
                parse_binding_state(&value)?,
                "binding_state",
            )?,
            "model_id" => set_once(
                &mut model_id,
                parse_positive_i64(&value, "model_id")?,
                "model_id",
            )?,
            "page" => set_once(&mut page, parse_positive_i64(&value, "page")?, "page")?,
            "page_size" => set_once(
                &mut page_size,
                parse_positive_i64(&value, "page_size")?,
                "page_size",
            )?,
            _ => {
                return Err(RateCardHttpError::bad_request(format!(
                    "unknown list query parameter `{key}`"
                )));
            }
        }
    }
    if name
        .as_ref()
        .is_some_and(|name: &String| name.trim().is_empty())
    {
        return Err(RateCardHttpError::bad_request(
            "name filter cannot be empty",
        ));
    }
    if binding_state == Some(RateCardBindingState::Unbound) && model_id.is_some() {
        return Err(RateCardHttpError::bad_request(
            "model_id cannot be combined with binding_state=UNBOUND",
        ));
    }
    version_features.sort_unstable();
    version_features.dedup();
    let page = page.unwrap_or(1);
    let page_size = page_size.unwrap_or(20);
    if page_size > 100 {
        return Err(RateCardHttpError::bad_request(
            "page_size must be between 1 and 100",
        ));
    }
    let offset = page
        .checked_sub(1)
        .and_then(|page| page.checked_mul(page_size))
        .ok_or_else(|| RateCardHttpError::bad_request("page offset is out of range"))?;
    Ok(ParsedListQuery {
        page,
        page_size,
        filter: RateCardListFilter {
            name,
            model_kind,
            currency,
            state,
            version_features,
            binding_state,
            model_id,
            offset,
            limit: page_size,
        },
    })
}

fn set_once<T>(slot: &mut Option<T>, value: T, name: &str) -> Result<(), RateCardHttpError> {
    if slot.replace(value).is_some() {
        return Err(RateCardHttpError::bad_request(format!(
            "query parameter `{name}` may only appear once"
        )));
    }
    Ok(())
}

fn required<T>(value: Option<T>, name: &str) -> Result<T, RateCardHttpError> {
    value.ok_or_else(|| RateCardHttpError::bad_request(format!("{name} is required")))
}

pub(super) fn parse_positive_i64(value: &str, name: &str) -> Result<i64, RateCardHttpError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| RateCardHttpError::bad_request(format!("{name} must be a positive integer")))
}

fn parse_model_kind(value: &str) -> Result<ModelKind, RateCardHttpError> {
    match value {
        "CHAT" => Ok(ModelKind::Chat),
        "EMBEDDING" => Ok(ModelKind::Embedding),
        "RERANK" => Ok(ModelKind::Rerank),
        _ => Err(RateCardHttpError::bad_request("invalid model_kind")),
    }
}

fn parse_card_state(value: &str) -> Result<CardState, RateCardHttpError> {
    match value {
        "ACTIVE" => Ok(CardState::Active),
        "ARCHIVED" => Ok(CardState::Archived),
        _ => Err(RateCardHttpError::bad_request("invalid state")),
    }
}

fn parse_version_feature(value: &str) -> Result<RateCardVersionFeature, RateCardHttpError> {
    match value {
        "HAS_DRAFT" => Ok(RateCardVersionFeature::HasDraft),
        "HAS_CURRENT" => Ok(RateCardVersionFeature::HasCurrent),
        "HAS_FUTURE" => Ok(RateCardVersionFeature::HasFuture),
        "HAS_HISTORY" => Ok(RateCardVersionFeature::HasHistory),
        "NO_PUBLISHED" => Ok(RateCardVersionFeature::NoPublished),
        _ => Err(RateCardHttpError::bad_request("invalid version_feature")),
    }
}

fn parse_binding_state(value: &str) -> Result<RateCardBindingState, RateCardHttpError> {
    match value {
        "BOUND" => Ok(RateCardBindingState::Bound),
        "UNBOUND" => Ok(RateCardBindingState::Unbound),
        _ => Err(RateCardHttpError::bad_request("invalid binding_state")),
    }
}

async fn list_rate_cards(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RateCardListResponse>, RateCardHttpError> {
    let query = parse_list_query(raw_query.as_deref())?;
    let RateCardListPage { total, items } = app_state
        .admin
        .rate_card
        .list(query.filter)
        .await
        .map_err(RateCardHttpError::from)?;
    Ok(HttpResult::new(RateCardListResponse {
        page: query.page,
        page_size: query.page_size,
        total,
        items,
    }))
}

async fn create_rate_card(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .create(CreateRateCardCommand {
                name: request.name,
                description: request.description,
                model_kind: request.model_kind,
                currency_code: request.currency_code,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn get_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .detail(id)
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn update_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<UpdateRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .update_metadata(UpdateRateCardMetadataCommand {
                rate_card_id: id,
                expected_card_revision: request.expected_card_revision,
                name: request.name,
                description: request.description,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn delete_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<CardRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<DeleteRateCardResponse>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    let receipt = app_state
        .admin
        .rate_card
        .delete(RateCardCardLifecycleCommand {
            rate_card_id: id,
            expected_card_revision: request.expected_card_revision,
        })
        .await
        .map_err(RateCardHttpError::from)?;
    Ok(HttpResult::new(DeleteRateCardResponse {
        rate_card_id: receipt.rate_card_id,
        card_revision: receipt.card_revision,
    }))
}

async fn archive_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<CardRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .archive(RateCardCardLifecycleCommand {
                rate_card_id: id,
                expected_card_revision: request.expected_card_revision,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn restore_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<CardRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .restore(RateCardCardLifecycleCommand {
                rate_card_id: id,
                expected_card_revision: request.expected_card_revision,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn create_rate_card_draft(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<CreateDraftRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .create_draft(CreateRateCardDraftCommand {
                rate_card_id: id,
                source_version_id: request.source_version_id,
                expected_card_revision: request.expected_card_revision,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn replace_rate_card_draft(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<ReplaceDraftRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: id,
                expected_draft_revision: request.expected_draft_revision,
                config: request.config.into(),
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn discard_rate_card_draft(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<DraftRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .discard_draft(RateCardDraftLifecycleCommand {
                rate_card_id: id,
                expected_card_revision: request.expected_card_revision,
                expected_draft_revision: request.expected_draft_revision,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn publish_rate_card_draft(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<DraftRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: id,
                expected_card_revision: request.expected_card_revision,
                expected_draft_revision: request.expected_draft_revision,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn cancel_rate_card_version(
    State(app_state): State<Arc<AppState>>,
    Path((id, version_id)): Path<(String, String)>,
    payload: Result<Json<CancelVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let id = parse_positive_i64(&id, "rate_card_id")?;
    let version_id = parse_positive_i64(&version_id, "version_id")?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .cancel_future_version(CancelRateCardVersionCommand {
                rate_card_id: id,
                version_id,
                expected_card_revision: request.expected_card_revision,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn copy_rate_card(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CopyRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, RateCardHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin
            .rate_card
            .copy_version(CopyRateCardVersionCommand {
                source_version_id: request.source_version_id,
                expected_source_draft_revision: request.expected_source_draft_revision,
                name: request.name,
                description: request.description,
            })
            .await
            .map_err(RateCardHttpError::from)?,
    ))
}

async fn preview_rate_card(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<PreviewRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<PreviewRateCardResponse>, RateCardHttpError> {
    let request = json_payload(payload)?;
    let pricing_at = request
        .pricing_at
        .unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
    let (source_kind, source) = match request.source {
        PreviewSourcePayload::PersistedVersion => {
            if request.rate_card_id.is_some()
                || request.version_number.is_some()
                || request.version_revision.is_some()
                || request.model_kind.is_some()
                || request.currency_code.is_some()
                || request.effective_from.is_some()
                || request.base.is_some()
                || !request.tiers.is_empty()
                || !request.tou_windows.is_empty()
            {
                return Err(RateCardHttpError::bad_request(
                    "PERSISTED_VERSION does not accept inline Draft fields",
                ));
            }
            (
                PreviewSourceKind::PersistedVersion,
                RateCardPreviewSourceCommand::PersistedVersion {
                    version_id: request.version_id,
                    expected_draft_revision: request.expected_draft_revision,
                },
            )
        }
        PreviewSourcePayload::InlineDraft => {
            if request.expected_draft_revision.is_some() {
                return Err(RateCardHttpError::bad_request(
                    "INLINE_DRAFT does not accept expected_draft_revision",
                ));
            }
            (
                PreviewSourceKind::InlineDraft,
                RateCardPreviewSourceCommand::InlineDraft {
                    rate_card_id: required(request.rate_card_id, "rate_card_id")?,
                    version_id: request.version_id,
                    version_number: required(request.version_number, "version_number")?,
                    version_revision: required(request.version_revision, "version_revision")?,
                    model_kind: required(request.model_kind, "model_kind")?,
                    currency_code: required(request.currency_code, "currency_code")?,
                    config: RateCardConfigCandidate {
                        effective_from: request.effective_from,
                        base: request.base.map(Into::into),
                        tiers: request.tiers.into_iter().map(Into::into).collect(),
                        tou_windows: request.tou_windows.into_iter().map(Into::into).collect(),
                    },
                },
            )
        }
    };
    let preview = app_state
        .admin
        .rate_card
        .preview(PreviewRateCardCommand {
            source,
            usage: request.usage,
            pricing_at,
            request_outcome: request.request_outcome,
        })
        .await
        .map_err(RateCardHttpError::from)?;
    Ok(HttpResult::new(PreviewRateCardResponse {
        source: source_kind,
        version_state: preview.version_state,
        result: preview.result,
    }))
}

pub fn create_rate_card_router() -> StateRouter {
    create_state_router().nest(
        "/rate-card",
        create_state_router()
            .route("/list", get(list_rate_cards))
            .route("/copy", post(copy_rate_card))
            .route("/preview", post(preview_rate_card))
            .route("/", post(create_rate_card))
            .route(
                "/{id}",
                get(get_rate_card)
                    .put(update_rate_card)
                    .delete(delete_rate_card),
            )
            .route("/{id}/archive", post(archive_rate_card))
            .route("/{id}/restore", post(restore_rate_card))
            .route("/{id}/draft/from-version", post(create_rate_card_draft))
            .route(
                "/{id}/draft",
                put(replace_rate_card_draft).delete(discard_rate_card_draft),
            )
            .route("/{id}/draft/publish", post(publish_rate_card_draft))
            .route(
                "/{id}/version/{version_id}/cancel",
                post(cancel_rate_card_version),
            ),
    )
}

#[cfg(test)]
mod tests {
    use std::{net::SocketAddr, sync::Arc};

    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Method, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{
        config::ClientIdentityConfig,
        controller::create_manager_router,
        cost::rate_card::{CurrencyCode, validate_card_metadata},
        database::{
            TestDatabase,
            rate_card::{CreateEmptyRateCardInput, RateCardRepository},
        },
        ingress::client_identity::ClientIdentityResolver,
        schema::enum_def::ModelKind,
        service::app_state::{AppState, create_test_app_state},
    };

    use super::{create_rate_card_router, parse_list_query};

    fn valid_config(effective_from: Option<i64>) -> Value {
        json!({
            "effective_from": effective_from,
            "base": {
                "min_total_input_tokens": 0,
                "items": [
                    {
                        "meter": "token.uncached_input",
                        "amount_picos": 1000,
                        "pricing_quantity": 1_000_000,
                        "charge_trigger": null
                    },
                    {
                        "meter": "token.output",
                        "amount_picos": 2000,
                        "pricing_quantity": 1_000_000,
                        "charge_trigger": null
                    },
                    {
                        "meter": "token.cache_write",
                        "amount_picos": 0,
                        "pricing_quantity": 1_000_000,
                        "charge_trigger": null
                    },
                    {
                        "meter": "token.cache_read",
                        "amount_picos": 0,
                        "pricing_quantity": 1_000_000,
                        "charge_trigger": null
                    }
                ]
            },
            "tiers": [],
            "tou_windows": []
        })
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
        let response = create_rate_card_router()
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

    async fn create_card(app_state: &Arc<AppState>, name: &str) -> Value {
        let (status, body) = send(
            app_state,
            Method::POST,
            "/rate-card",
            Some(json!({
                "name": name,
                "description": null,
                "model_kind": "CHAT",
                "currency_code": "USD"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected create response: {body}");
        body["data"].clone()
    }

    #[tokio::test]
    async fn rate_card_controller_lifecycle_routes_and_response_shapes_are_operable() {
        let database =
            TestDatabase::new_sqlite_default("rate-card-controller-lifecycle.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let created = create_card(&app_state, "Controller lifecycle").await;
        let card_id = created["id"].as_i64().unwrap();
        let draft_id = created["draft"]["id"].as_i64().unwrap();
        assert_eq!(created["revision"], 0);
        assert_eq!(created["draft"]["revision"], 0);
        assert!(
            created["warnings"]
                .as_array()
                .unwrap()
                .contains(&json!("NO_CURRENT_VERSION"))
        );

        let (status, updated) = send(
            &app_state,
            Method::PUT,
            &format!("/rate-card/{card_id}"),
            Some(json!({
                "expected_card_revision": 0,
                "name": "Controller lifecycle renamed",
                "description": "updated"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["data"]["revision"], 1);

        let mut draft_request = valid_config(None);
        draft_request["expected_draft_revision"] = json!(0);
        let (status, replaced) = send(
            &app_state,
            Method::PUT,
            &format!("/rate-card/{card_id}/draft"),
            Some(draft_request),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected replace response: {replaced}"
        );
        assert_eq!(replaced["data"]["draft"]["revision"], 1);

        let before_preview = chrono::Utc::now().timestamp_millis();
        let (status, preview) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "PERSISTED_VERSION",
                "version_id": draft_id,
                "expected_draft_revision": 1,
                "usage": {
                    "token.uncached_input": 1_000_000,
                    "token.output": 1_000_000
                },
                "request_outcome": "UPSTREAM_SUCCESS"
            })),
        )
        .await;
        let after_preview = chrono::Utc::now().timestamp_millis();
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected Preview response: {preview}"
        );
        assert_eq!(preview["data"]["source"], "PERSISTED_VERSION");
        assert_eq!(preview["data"]["version_state"], "DRAFT");
        assert_eq!(preview["data"]["promotion_multiplier_ppm"], 1_000_000);
        assert_eq!(
            preview["data"]["total_amount_picos"], 3000,
            "unexpected Preview calculation: {preview}"
        );
        assert!(
            (before_preview..=after_preview)
                .contains(&preview["data"]["pricing_at"].as_i64().unwrap())
        );
        assert_eq!(
            RateCardRepository::load(&app_state.database, card_id)
                .await
                .unwrap()
                .unwrap()
                .draft()
                .unwrap()
                .revision
                .get(),
            1,
            "Preview must not mutate the Draft"
        );

        let (status, published) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/draft/publish"),
            Some(json!({
                "expected_card_revision": 1,
                "expected_draft_revision": 1
            })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected publish response: {published}"
        );
        assert_eq!(published["data"]["revision"], 2);
        assert_eq!(published["data"]["current_version"]["id"], draft_id);

        let (status, persisted_preview) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "PERSISTED_VERSION",
                "version_id": draft_id,
                "usage": {},
                "pricing_at": chrono::Utc::now().timestamp_millis(),
                "request_outcome": "UPSTREAM_DISPATCHED_ONLY"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(persisted_preview["data"]["version_state"], "PUBLISHED");

        let (status, copied) = send(
            &app_state,
            Method::POST,
            "/rate-card/copy",
            Some(json!({
                "source_version_id": draft_id,
                "expected_source_draft_revision": null,
                "name": "Controller copied",
                "description": null
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "unexpected copy response: {copied}");
        assert_ne!(copied["data"]["id"], card_id);
        assert_eq!(copied["data"]["draft"]["effective_from"], Value::Null);

        let (status, with_draft) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/draft/from-version"),
            Some(json!({
                "source_version_id": draft_id,
                "expected_card_revision": 2
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let new_draft_id = with_draft["data"]["draft"]["id"].as_i64().unwrap();
        let future = chrono::Utc::now().timestamp_millis() + 600_000;
        let mut future_draft = valid_config(Some(future));
        future_draft["expected_draft_revision"] = json!(0);
        let (status, _) = send(
            &app_state,
            Method::PUT,
            &format!("/rate-card/{card_id}/draft"),
            Some(future_draft),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, future_published) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/draft/publish"),
            Some(json!({
                "expected_card_revision": 3,
                "expected_draft_revision": 1
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            future_published["data"]["next_future_version"]["id"],
            new_draft_id
        );
        let (status, future_preview) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "PERSISTED_VERSION",
                "version_id": new_draft_id,
                "usage": {},
                "request_outcome": "UPSTREAM_SUCCESS"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(future_preview["data"]["version_state"], "PUBLISHED");
        let (status, cancelled) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/version/{new_draft_id}/cancel"),
            Some(json!({"expected_card_revision": 4})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cancelled["data"]["revision"], 5);
        let (status, cancelled_preview) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "PERSISTED_VERSION",
                "version_id": new_draft_id,
                "usage": {},
                "request_outcome": "UPSTREAM_SUCCESS"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cancelled_preview["data"]["version_state"], "CANCELLED");

        let (status, historical_source) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/draft/from-version"),
            Some(json!({
                "source_version_id": draft_id,
                "expected_card_revision": 5
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let historical_replacement_id = historical_source["data"]["draft"]["id"].as_i64().unwrap();
        let mut immediate_replacement = valid_config(None);
        immediate_replacement["expected_draft_revision"] = json!(0);
        let (status, _) = send(
            &app_state,
            Method::PUT,
            &format!("/rate-card/{card_id}/draft"),
            Some(immediate_replacement),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, historical_detail) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/draft/publish"),
            Some(json!({
                "expected_card_revision": 6,
                "expected_draft_revision": 1
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            historical_detail["data"]["current_version"]["id"],
            historical_replacement_id
        );
        assert!(
            historical_detail["data"]["versions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|version| version["id"] == draft_id && version["phase"] == "HISTORICAL")
        );
        let (status, historical_preview) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "PERSISTED_VERSION",
                "version_id": draft_id,
                "usage": {},
                "request_outcome": "UPSTREAM_SUCCESS"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(historical_preview["data"]["version_state"], "PUBLISHED");

        let (status, archived) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/archive"),
            Some(json!({"expected_card_revision": 7})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(archived["data"]["state"], "ARCHIVED");
        let (status, restored) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/restore"),
            Some(json!({"expected_card_revision": 8})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(restored["data"]["state"], "ACTIVE");

        let (status, discard_source) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/draft/from-version"),
            Some(json!({
                "source_version_id": draft_id,
                "expected_card_revision": 9
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let discard_revision = discard_source["data"]["revision"].as_i64().unwrap();
        let (status, discarded) = send(
            &app_state,
            Method::DELETE,
            &format!("/rate-card/{card_id}/draft"),
            Some(json!({
                "expected_card_revision": discard_revision,
                "expected_draft_revision": 0
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(discarded["data"]["draft"], Value::Null);

        let (status, detail) = send(
            &app_state,
            Method::GET,
            &format!("/rate-card/{card_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["data"]["id"], card_id);
        assert_eq!(detail["data"]["versions"].as_array().unwrap().len(), 3);

        let scratch = create_card(&app_state, "Controller delete scratch").await;
        let scratch_id = scratch["id"].as_i64().unwrap();
        let (status, deleted) = send(
            &app_state,
            Method::DELETE,
            &format!("/rate-card/{scratch_id}"),
            Some(json!({"expected_card_revision": 0})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(deleted["data"]["rate_card_id"], scratch_id);

        let (status, list) = send(
            &app_state,
            Method::GET,
            "/rate-card/list?page=1&page_size=20&name=controller",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["data"]["page"], 1);
        assert!(list["data"]["total"].as_i64().unwrap() >= 2);
    }

    #[tokio::test]
    async fn rate_card_controller_list_filters_or_features_and_validate_pagination() {
        let database = TestDatabase::new_sqlite_default("rate-card-controller-list.sqlite").await;
        let runtime = database.runtime();
        let now = chrono::Utc::now().timestamp_millis();
        for (id, name, kind, currency) in [
            (91_001, "Draft alpha", ModelKind::Embedding, "USD"),
            (91_002, "Current alpha", ModelKind::Embedding, "CNY"),
            (91_003, "Future beta", ModelKind::Chat, "USD"),
            (91_004, "History alpha", ModelKind::Embedding, "USD"),
            (91_005, "Draft beta", ModelKind::Chat, "USD"),
        ] {
            RateCardRepository::create_empty(
                runtime.as_ref(),
                CreateEmptyRateCardInput {
                    rate_card_id: id,
                    draft_version_id: id + 1_000,
                    metadata: validate_card_metadata(name, None).unwrap(),
                    model_kind: kind,
                    currency: CurrencyCode::parse(currency).unwrap(),
                    created_at: 10,
                },
            )
            .await
            .unwrap();
        }
        database
            .execute_sqlite_batch(format!(
                "UPDATE rate_card_version SET state='PUBLISHED', revision=1,
                    effective_from=100 WHERE id=92002;
                 UPDATE rate_card_version SET state='PUBLISHED', revision=1,
                    effective_from={} WHERE id=92003;
                 UPDATE rate_card_version SET state='PUBLISHED', revision=1,
                    effective_from=100 WHERE id=92004;
                 UPDATE rate_card SET state='ARCHIVED' WHERE id=91004;
                 INSERT INTO rate_card_version VALUES
                    (93004, 91004, 2, 'PUBLISHED', 1, 200, 10, 10);
                 INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES (94001, 'list-provider', 'List Provider', 'QUEUE', TRUE, 1, 1);
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES (
                    94002, 94001, 'list-model', NULL, 'EMBEDDING',
                    'INHERIT_ALL', TRUE, 1, 1
                 );
                 INSERT INTO model_rate_card_binding VALUES (94002, 91002, 0, 1, 1);",
                now + 600_000
            ))
            .await
            .unwrap();
        let app_state = create_test_app_state(database.clone()).await;

        for (query, expected) in [
            ("version_feature=HAS_DRAFT", vec![91_005, 91_001]),
            ("version_feature=HAS_CURRENT", vec![91_004, 91_002]),
            ("version_feature=HAS_FUTURE", vec![91_003]),
            ("version_feature=HAS_HISTORY", vec![91_004]),
            ("version_feature=NO_PUBLISHED", vec![91_005, 91_001]),
            ("binding_state=BOUND", vec![91_002]),
            (
                "binding_state=UNBOUND",
                vec![91_005, 91_004, 91_003, 91_001],
            ),
            ("model_id=94002", vec![91_002]),
            ("state=ARCHIVED", vec![91_004]),
        ] {
            let (status, body) = send(
                &app_state,
                Method::GET,
                &format!("/rate-card/list?page_size=100&{query}"),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "query {query} failed: {body}");
            assert_eq!(
                body["data"]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["id"].as_i64().unwrap())
                    .collect::<Vec<_>>(),
                expected,
                "unexpected ids for {query}"
            );
        }

        let (status, union) = send(
            &app_state,
            Method::GET,
            "/rate-card/list?page_size=100&version_feature=HAS_FUTURE&version_feature=NO_PUBLISHED",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(union["data"]["total"], 3);
        let (status, combined) = send(
            &app_state,
            Method::GET,
            "/rate-card/list?page_size=100&name=alpha&model_kind=EMBEDDING&currency=USD&state=ACTIVE",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(combined["data"]["total"], 1);
        let (status, page) = send(
            &app_state,
            Method::GET,
            "/rate-card/list?page=2&page_size=2",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(page["data"]["total"], 5);
        assert_eq!(
            page["data"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            vec![91_003, 91_002]
        );
        let (status, deep) = send(
            &app_state,
            Method::GET,
            "/rate-card/list?page=999&page_size=100",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(deep["data"]["items"].as_array().unwrap().is_empty());

        for query in [
            "page=0",
            "page_size=101",
            "model_kind=UNKNOWN",
            "currency=ZZZ",
            "state=UNKNOWN",
            "version_feature=UNKNOWN",
            "binding_state=UNKNOWN",
            "model_id=94002&binding_state=UNBOUND",
            "name=a&name=b",
            "unknown=value",
        ] {
            let (status, body) = send(
                &app_state,
                Method::GET,
                &format!("/rate-card/list?{query}"),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "query {query}: {body}");
            assert_eq!(body["code"], 1501);
        }
        assert_eq!(parse_list_query(None).unwrap().page_size, 20);
    }

    #[tokio::test]
    async fn rate_card_controller_preview_inline_issues_and_error_codes_are_stable() {
        let database =
            TestDatabase::new_sqlite_default("rate-card-controller-preview-error.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let card_count_before = RateCardRepository::list(
            &app_state.database,
            crate::database::rate_card::RateCardListFilter {
                limit: 100,
                ..Default::default()
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap()
        .total;
        let (status, inline) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "INLINE_DRAFT",
                "rate_card_id": 1,
                "version_id": 2,
                "version_number": 1,
                "version_revision": 0,
                "model_kind": "CHAT",
                "currency_code": "USD",
                "effective_from": null,
                "base": {
                    "min_total_input_tokens": 0,
                    "items": [{
                        "meter": "token.uncached_input",
                        "amount_picos": 9223372036854775807_i64,
                        "pricing_quantity": 1,
                        "charge_trigger": null
                    }]
                },
                "tiers": [],
                "tou_windows": [],
                "usage": {
                    "token.uncached_input": 9223372036854775807_i64,
                    "token.output": 1
                },
                "pricing_at": 1000,
                "request_outcome": "UPSTREAM_SUCCESS"
            })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected inline response: {inline}"
        );
        assert_eq!(inline["data"]["source"], "INLINE_DRAFT");
        assert_eq!(inline["data"]["version_state"], "DRAFT");
        assert_eq!(inline["data"]["complete"], false);
        let issue_kinds = inline["data"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue["kind"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(issue_kinds.contains(&"missing_price"));
        assert!(issue_kinds.contains(&"overflow"));

        let mut missing_usage_request = valid_config(None);
        missing_usage_request["source"] = json!("INLINE_DRAFT");
        missing_usage_request["rate_card_id"] = json!(3);
        missing_usage_request["version_id"] = json!(4);
        missing_usage_request["version_number"] = json!(1);
        missing_usage_request["version_revision"] = json!(0);
        missing_usage_request["model_kind"] = json!("CHAT");
        missing_usage_request["currency_code"] = json!("USD");
        missing_usage_request["usage"] = json!({"token.uncached_input": null});
        missing_usage_request["pricing_at"] = json!(1000);
        missing_usage_request["request_outcome"] = json!("UPSTREAM_SUCCESS");
        let (status, missing_usage) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(missing_usage_request),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            missing_usage["data"]["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["kind"] == "missing_usage")
        );

        let (status, trigger) = send(
            &app_state,
            Method::POST,
            "/rate-card/preview",
            Some(json!({
                "source": "INLINE_DRAFT",
                "rate_card_id": 5,
                "version_id": 6,
                "version_number": 1,
                "version_revision": 0,
                "model_kind": "CHAT",
                "currency_code": "USD",
                "effective_from": null,
                "base": {
                    "min_total_input_tokens": 0,
                    "items": [{
                        "meter": "request.count",
                        "amount_picos": 100,
                        "pricing_quantity": 1,
                        "charge_trigger": "UPSTREAM_SUCCESS"
                    }]
                },
                "tiers": [],
                "tou_windows": [],
                "usage": {"request.count": 1},
                "pricing_at": 1000,
                "request_outcome": "UPSTREAM_DISPATCHED_ONLY"
            })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "unexpected trigger Preview: {trigger}"
        );
        assert_eq!(trigger["data"]["complete"], true);
        assert_eq!(trigger["data"]["total_amount_picos"], 0);
        assert_eq!(trigger["data"]["lines"][0]["trigger_matched"], false);
        let card_count_after = RateCardRepository::list(
            &app_state.database,
            crate::database::rate_card::RateCardListFilter {
                limit: 100,
                ..Default::default()
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap()
        .total;
        assert_eq!(
            card_count_after, card_count_before,
            "inline Preview must not write"
        );

        let created = create_card(&app_state, "Error mapping card").await;
        let card_id = created["id"].as_i64().unwrap();
        let draft_id = created["draft"]["id"].as_i64().unwrap();
        for (method, uri, body, expected_status, expected_code) in [
            (
                Method::POST,
                "/rate-card".to_string(),
                Some(json!({
                    "name": "Bad currency",
                    "description": null,
                    "model_kind": "CHAT",
                    "currency_code": "ZZZ"
                })),
                StatusCode::BAD_REQUEST,
                1501,
            ),
            (
                Method::GET,
                "/rate-card/999999".to_string(),
                None,
                StatusCode::NOT_FOUND,
                1502,
            ),
            (
                Method::GET,
                "/rate-card/not-an-id".to_string(),
                None,
                StatusCode::BAD_REQUEST,
                1501,
            ),
            (
                Method::POST,
                "/rate-card/preview".to_string(),
                Some(json!({
                    "source": "PERSISTED_VERSION",
                    "version_id": 999999,
                    "usage": {},
                    "request_outcome": "UPSTREAM_SUCCESS"
                })),
                StatusCode::NOT_FOUND,
                1503,
            ),
            (
                Method::POST,
                "/rate-card/preview".to_string(),
                Some(json!({
                    "source": "PERSISTED_VERSION",
                    "version_id": draft_id,
                    "usage": {},
                    "request_outcome": "UPSTREAM_SUCCESS"
                })),
                StatusCode::BAD_REQUEST,
                1501,
            ),
            (
                Method::POST,
                "/rate-card/preview".to_string(),
                Some(json!({
                    "source": "PERSISTED_VERSION",
                    "version_id": draft_id,
                    "expected_draft_revision": 99,
                    "usage": {},
                    "request_outcome": "UPSTREAM_SUCCESS"
                })),
                StatusCode::CONFLICT,
                1505,
            ),
            (
                Method::PUT,
                format!("/rate-card/{card_id}"),
                Some(json!({
                    "expected_card_revision": 99,
                    "name": "Stale",
                    "description": null
                })),
                StatusCode::CONFLICT,
                1505,
            ),
            (
                Method::POST,
                "/rate-card".to_string(),
                Some(json!({
                    "name": "Error mapping card",
                    "description": null,
                    "model_kind": "CHAT",
                    "currency_code": "USD"
                })),
                StatusCode::CONFLICT,
                1504,
            ),
            (
                Method::POST,
                "/rate-card".to_string(),
                Some(json!({
                    "name": "Unknown field",
                    "description": null,
                    "model_kind": "CHAT",
                    "currency_code": "USD",
                    "unexpected": true
                })),
                StatusCode::BAD_REQUEST,
                1501,
            ),
        ] {
            let (status, response) = send(&app_state, method, &uri, body).await;
            assert_eq!(
                status, expected_status,
                "unexpected response for {uri}: {response}"
            );
            assert_eq!(
                response["code"], expected_code,
                "unexpected response for {uri}"
            );
        }

        let (status, state_conflict) = send(
            &app_state,
            Method::POST,
            &format!("/rate-card/{card_id}/archive"),
            Some(json!({"expected_card_revision": 0})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(state_conflict["code"], 1507);

        database
            .execute_sqlite_batch("ALTER TABLE rate_card RENAME TO rate_card_unavailable;")
            .await
            .unwrap();
        let (status, database_error) = send(&app_state, Method::GET, "/rate-card/list", None).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(database_error["code"], 1100);
        assert_eq!(database_error["msg"], "Rate Card database operation failed");
    }

    #[test]
    fn manager_rate_card_openapi_matches_routes_dtos_and_error_contracts() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-rate-card.openapi.yaml"
        ))
        .expect("manager Rate Card OpenAPI should parse");
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.1"));
        assert_eq!(
            document["x-cyder-default-cache-control"].as_str(),
            Some("no-store")
        );

        let expected_operations: [(&str, &str, &[u64]); 18] = [
            ("/ai/manager/api/rate-card/list", "get", &[1501]),
            ("/ai/manager/api/rate-card", "post", &[1501, 1504]),
            ("/ai/manager/api/rate-card/{id}", "get", &[1501, 1502]),
            (
                "/ai/manager/api/rate-card/{id}",
                "put",
                &[1501, 1502, 1504, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}",
                "delete",
                &[1501, 1502, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/archive",
                "post",
                &[1501, 1502, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/restore",
                "post",
                &[1501, 1502, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/draft/from-version",
                "post",
                &[1501, 1502, 1503, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/draft",
                "put",
                &[1501, 1502, 1503, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/draft",
                "delete",
                &[1501, 1502, 1503, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/draft/publish",
                "post",
                &[1501, 1502, 1503, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/{id}/version/{version_id}/cancel",
                "post",
                &[1501, 1502, 1503, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/copy",
                "post",
                &[1501, 1503, 1504, 1505, 1507],
            ),
            (
                "/ai/manager/api/rate-card/preview",
                "post",
                &[1501, 1503, 1505],
            ),
            (
                "/ai/manager/api/model/{id}/rate-card-binding",
                "put",
                &[1002, 1501, 1502, 1506, 1507, 1508, 1509],
            ),
            (
                "/ai/manager/api/model/{id}/rate-card-binding",
                "delete",
                &[1002, 1501, 1506],
            ),
            (
                "/ai/manager/api/model/{id}/rate-card/quick-create",
                "post",
                &[1002, 1501, 1504, 1506, 1507, 1508],
            ),
            (
                "/ai/manager/api/model/{id}/rate-card/publish-and-bind",
                "post",
                &[1002, 1501, 1502, 1503, 1505, 1506, 1507, 1508],
            ),
        ];

        let documented_operation_count = document["paths"]
            .as_mapping()
            .expect("paths should be a mapping")
            .values()
            .map(|path| {
                path.as_mapping()
                    .expect("path item should be a mapping")
                    .keys()
                    .filter_map(serde_yaml::Value::as_str)
                    .filter(|key| matches!(*key, "get" | "post" | "put" | "delete"))
                    .count()
            })
            .sum::<usize>();
        assert_eq!(documented_operation_count, expected_operations.len());

        for (path, method, expected_domain_codes) in expected_operations {
            let operation = &document["paths"][path][method];
            assert!(operation.is_mapping(), "missing {method} {path}");
            let codes = operation["x-cyder-error-codes"]
                .as_sequence()
                .expect("operation error codes should be a sequence")
                .iter()
                .filter_map(serde_yaml::Value::as_u64)
                .collect::<Vec<_>>();
            let domain_codes = codes
                .iter()
                .copied()
                .filter(|code| *code == 1002 || *code >= 1501)
                .collect::<Vec<_>>();
            assert_eq!(domain_codes, expected_domain_codes, "{method} {path}");
            assert!(codes.contains(&1431), "{method} {path} must document auth");
            for status in ["200", "401", "500", "503"] {
                assert!(
                    operation["responses"][status].is_mapping(),
                    "{method} {path} must document {status}"
                );
            }

            let success_ref = operation["responses"]["200"]["$ref"]
                .as_str()
                .expect("success must reference an explicit response");
            let response_name = success_ref.rsplit('/').next().unwrap();
            assert_eq!(
                document["components"]["responses"][response_name]["headers"]
                    ["Cache-Control"]["$ref"]
                    .as_str(),
                Some("#/components/headers/NoStore")
            );
        }

        assert_eq!(
            document["components"]["schemas"]["PreviewRateCardRequest"]["discriminator"]
                ["propertyName"]
                .as_str(),
            Some("source")
        );
        assert_eq!(
            document["components"]["schemas"]["BindingExpectation"]["discriminator"]
                ["propertyName"]
                .as_str(),
            Some("kind")
        );
        assert!(
            document["paths"]["/ai/manager/api/model/{id}/rate-card-binding"]["delete"]
                ["requestBody"]["required"]
                .as_bool()
                .unwrap()
        );
        assert!(
            document["components"]["schemas"]["CurrencyCode"]["enum"].is_null(),
            "backend currency must not be restricted to the frontend CNY/USD selector"
        );
        assert_eq!(
            document["components"]["schemas"]["PriceItem"]["properties"]["amount_picos"]["type"]
                .as_str(),
            Some("integer")
        );
        assert_eq!(
            document["components"]["schemas"]["PricingPreviewResult"]["properties"]
                ["promotion_multiplier_ppm"]["const"]
                .as_u64(),
            Some(1_000_000)
        );
        assert!(
            document["components"]["schemas"]["ModelRateCardSummary"]["properties"]["amount_picos"]
                .is_null()
        );
        let issue_kinds = document["components"]["schemas"]["PricingIssueKind"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>();
        assert_eq!(
            issue_kinds,
            [
                "missing_price",
                "missing_usage",
                "tier_basis_unavailable",
                "overflow"
            ]
        );

        for retired_path in [
            "/ai/manager/api/cost/catalog",
            "/ai/manager/api/cost/preview",
            "/ai/manager/api/model/{id}/prices",
            "/ai/manager/api/model/{id}/price",
        ] {
            assert!(
                document["paths"][retired_path].is_null(),
                "retired path must not be documented: {retired_path}"
            );
        }
    }

    #[tokio::test]
    async fn rate_card_controller_manager_route_is_protected_by_manager_auth() {
        let database = TestDatabase::new_sqlite_default("rate-card-controller-auth.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let mut request = Request::builder()
            .method(Method::GET)
            .uri("/manager/api/rate-card/list")
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_200))));
        let response = create_manager_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(app_state)
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1431);
    }
}
