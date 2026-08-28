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

use {
    crate::service::{
        admin::rate_card::{
            CancelRateCardVersionCommand, CopyRateCardVersionCommand, CreateRateCardCommand,
            CreateRateCardDraftCommand, PreviewRateCardCommand, RateCardAdminConflictKind,
            RateCardAdminError, RateCardAdminFailure, RateCardAdminMissingKind,
            RateCardCardLifecycleCommand, RateCardDetail, RateCardDraftLifecycleCommand,
            RateCardListPage, RateCardPreviewSourceCommand, RateCardSummary,
            ReplaceRateCardDraftCommand, UpdateRateCardMetadataCommand,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    crate::utils::HttpResult,
    cyder_domain::cost::rate_card::{
        CardState, ChargeTrigger, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
        PricingPreviewResult, RateCardBindingState, RateCardConfigCandidate, RateCardListFilter,
        RateCardVersionFeature, RequestOutcome, TouWindowCandidate, VersionState,
    },
    cyder_domain::enums::ModelKind,
    cyder_domain::usage::UsageMeter,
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
        match error.into_failure() {
            RateCardAdminFailure::InvalidRequest(message) => Self::bad_request(message),
            RateCardAdminFailure::Missing { kind, message } => Self::not_found(
                match kind {
                    RateCardAdminMissingKind::Card => 1502,
                    RateCardAdminMissingKind::Version => 1503,
                    RateCardAdminMissingKind::Model => 1002,
                },
                message,
            ),
            RateCardAdminFailure::Conflict { kind, message } => Self::conflict(
                match kind {
                    RateCardAdminConflictKind::Name => 1504,
                    RateCardAdminConflictKind::Revision => 1505,
                    RateCardAdminConflictKind::Binding => 1506,
                    RateCardAdminConflictKind::State => 1507,
                    RateCardAdminConflictKind::ModelKind => 1508,
                    RateCardAdminConflictKind::NoEffectiveVersion => 1509,
                },
                message,
            ),
            RateCardAdminFailure::Internal => Self::internal(),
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
        .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
        .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
            .admin()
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
        .admin()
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

pub(super) fn create_rate_card_router() -> StateRouter {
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
mod tests;
