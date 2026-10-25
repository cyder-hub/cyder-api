use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;

use {
    crate::service::{
        admin::fx_rate::{
            ConfigureAutomaticFxSourceCommand, FxCurrentRatesView, FxRateAdminError,
            FxRateFactCursor, FxRateFactPageView, FxRateFactView, FxRateStatus, FxRefreshResult,
            MAX_FX_FACT_LIST_LIMIT, ManualFxRateResult, RecordManualFxRateCommand,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    crate::utils::HttpResult,
};

const DEFAULT_FACT_LIMIT: i64 = 50;

#[derive(Debug)]
struct FxRateHttpError {
    status: StatusCode,
    code: usize,
    message: String,
    committed_pair: Option<(i64, Option<i64>)>,
}

impl FxRateHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            committed_pair: None,
            status: StatusCode::BAD_REQUEST,
            code: 1522,
            message: message.into(),
        }
    }

    fn cursor() -> Self {
        Self {
            committed_pair: None,
            status: StatusCode::BAD_REQUEST,
            code: 1523,
            message: "FX fact cursor was not found".to_string(),
        }
    }

    fn not_found() -> Self {
        Self {
            committed_pair: None,
            status: StatusCode::NOT_FOUND,
            code: 1002,
            message: "FX fact was not found".to_string(),
        }
    }

    fn conflict(code: usize, message: impl Into<String>) -> Self {
        Self {
            committed_pair: None,
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            committed_pair: None,
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "FX rate operation failed".to_string(),
        }
    }

    fn unavailable() -> Self {
        Self {
            committed_pair: None,
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: 1526,
            message: "FX rate operation is temporarily unavailable".to_string(),
        }
    }
}

impl From<FxRateAdminError> for FxRateHttpError {
    fn from(error: FxRateAdminError) -> Self {
        match error {
            FxRateAdminError::CommittedSourceUnavailable { pair } => Self {
                committed_pair: Some((pair.revision(), pair.current_fact_id())),
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: 1527,
                message: "FX source configuration committed; read current state before retrying"
                    .into(),
            },
            FxRateAdminError::PermissionDenied => Self {
                committed_pair: None,
                status: StatusCode::FORBIDDEN,
                code: 1006,
                message: "Forbidden".into(),
            },
            FxRateAdminError::Persistence(_) => Self::internal(),
            FxRateAdminError::Validation(message) => Self::validation(message),
            FxRateAdminError::RefreshInProgress => {
                Self::conflict(1525, "FX automatic refresh is already in progress")
            }
            FxRateAdminError::CursorNotFound => Self::cursor(),
            FxRateAdminError::SourceStateConflict => {
                Self::conflict(1524, "FX source state changed during the operation")
            }
            FxRateAdminError::MutationTask | FxRateAdminError::Unavailable => Self::unavailable(),
            FxRateAdminError::Internal => Self::internal(),
        }
    }
}

impl IntoResponse for FxRateHttpError {
    fn into_response(self) -> Response {
        if let Some((revision, current_fact_id)) = self.committed_pair {
            return (self.status, Json(serde_json::json!({
                "code": self.code, "symbol": "FX_SOURCE_COMMITTED_FOLLOWUP_FAILED", "msg": self.message,
                "committed": true, "resource": { "type": "FX_SOURCE", "revision": revision, "current_fact_id": current_fact_id },
            }))).into_response();
        }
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualFxRateRequest {
    expected_revision: i64,
    #[serde(deserialize_with = "deserialize_fact_id")]
    expected_fact_id: Option<i64>,
    rate_picos: String,
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AutomaticFxSourceRequest {
    expected_revision: i64,
    #[serde(deserialize_with = "deserialize_fact_id")]
    expected_fact_id: Option<i64>,
    enabled: bool,
}

fn deserialize_fact_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i64>, D::Error> {
    Option::<i64>::deserialize(deserializer)
}
fn validate_pair(revision: i64, fact_id: Option<i64>) -> Result<(), FxRateHttpError> {
    cyder_domain::fx::v2::FxStatePairV2::try_new(revision,fact_id)
        .map(|_|()).map_err(|_|FxRateHttpError::validation("expected_revision must be non-negative and expected_fact_id must be positive or null"))
}

fn json_payload<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, FxRateHttpError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|error| FxRateHttpError::validation(format!("invalid JSON body: {error}")))
}

async fn fx_rate_status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<FxRateStatus>, FxRateHttpError> {
    Ok(HttpResult::new(app_state.admin().fx_rate.status().await?))
}

async fn list_fx_rate_facts(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<FxRateFactPageView>, FxRateHttpError> {
    let (cursor, limit) = parse_fact_query(raw_query.as_deref())?;
    Ok(HttpResult::new(
        app_state.admin().fx_rate.list_facts(cursor, limit).await?,
    ))
}

async fn get_fx_rate_fact(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<FxRateFactView>, FxRateHttpError> {
    if id <= 0 {
        return Err(FxRateHttpError::validation("FX fact id must be positive"));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .fx_rate
            .get_fact(id)
            .await?
            .ok_or_else(FxRateHttpError::not_found)?,
    ))
}

async fn get_current_fx_rates(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<FxCurrentRatesView>, FxRateHttpError> {
    Ok(HttpResult::new(app_state.admin().fx_rate.current().await?))
}

async fn record_manual_fx_rate(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<ManualFxRateRequest>, JsonRejection>,
) -> Result<HttpResult<ManualFxRateResult>, FxRateHttpError> {
    let request = json_payload(payload)?;
    validate_pair(request.expected_revision, request.expected_fact_id)?;
    let rate_picos = parse_rate_picos(&request.rate_picos)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .fx_rate
            .record_manual_audited(
                &actor,
                RecordManualFxRateCommand {
                    expected_revision: request.expected_revision,
                    expected_fact_id: request.expected_fact_id,
                    rate_picos,
                    reason: request.reason,
                },
            )
            .await?,
    ))
}

async fn configure_automatic_fx_source(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<AutomaticFxSourceRequest>, JsonRejection>,
) -> Result<HttpResult<FxRefreshResult>, FxRateHttpError> {
    let request = json_payload(payload)?;
    validate_pair(request.expected_revision, request.expected_fact_id)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .fx_rate
            .configure_automatic_source_audited(
                &actor,
                ConfigureAutomaticFxSourceCommand {
                    expected_revision: request.expected_revision,
                    expected_fact_id: request.expected_fact_id,
                    enabled: request.enabled,
                },
            )
            .await?,
    ))
}

async fn refresh_fx_rate(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
) -> Result<HttpResult<FxRefreshResult>, FxRateHttpError> {
    Ok(HttpResult::new(
        app_state.admin().fx_rate.refresh_audited(&actor).await?,
    ))
}

fn parse_fact_query(
    raw_query: Option<&str>,
) -> Result<(Option<FxRateFactCursor>, i64), FxRateHttpError> {
    let mut cursor_effective_at = None;
    let mut cursor_id = None;
    let mut limit = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        let slot = match key.as_ref() {
            "cursor_effective_at" => &mut cursor_effective_at,
            "cursor_id" => &mut cursor_id,
            "limit" => &mut limit,
            _ => {
                return Err(FxRateHttpError::validation(
                    "FX fact query contains an unknown parameter",
                ));
            }
        };
        if slot.is_some() {
            return Err(FxRateHttpError::validation(
                "FX fact query contains a repeated parameter",
            ));
        }
        *slot = Some(
            value
                .parse::<i64>()
                .map_err(|_| FxRateHttpError::validation(format!("{key} is invalid")))?,
        );
    }
    let cursor = match (cursor_effective_at, cursor_id) {
        (None, None) => None,
        (Some(effective_at), Some(id)) if effective_at >= 0 && id > 0 => {
            Some(FxRateFactCursor { effective_at, id })
        }
        _ => {
            return Err(FxRateHttpError::validation(
                "cursor_effective_at and cursor_id must be supplied together",
            ));
        }
    };
    let limit = limit.unwrap_or(DEFAULT_FACT_LIMIT);
    if !(1..=MAX_FX_FACT_LIST_LIMIT).contains(&limit) {
        return Err(FxRateHttpError::validation(
            "limit must be between 1 and 200",
        ));
    }
    Ok((cursor, limit))
}

fn parse_rate_picos(value: &str) -> Result<i64, FxRateHttpError> {
    if value.is_empty()
        || value.len() > 19
        || value.starts_with('0')
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(FxRateHttpError::validation(
            "rate_picos must match ^[1-9][0-9]{0,18}$",
        ));
    }
    value.parse::<i64>().map_err(|_| {
        FxRateHttpError::validation("rate_picos exceeds the supported positive i64 range")
    })
}

pub(super) fn create_fx_rate_router() -> StateRouter {
    create_state_router().nest(
        "/fx-rates",
        create_state_router()
            .route("/status", get(fx_rate_status))
            .route("/current", get(get_current_fx_rates))
            .route("/facts", get(list_fx_rate_facts))
            .route("/facts/{id}", get(get_fx_rate_fact))
            .route("/manual", post(record_manual_fx_rate))
            .route(
                "/automatic-source",
                axum::routing::put(configure_automatic_fx_source),
            )
            .route("/refresh", post(refresh_fx_rate))
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests;
