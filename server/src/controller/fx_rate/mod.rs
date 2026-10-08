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
use uuid::Uuid;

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
    cyder_domain::cost::rate_card::CurrencyCode,
};

const DEFAULT_FACT_LIMIT: i64 = 50;

#[derive(Debug)]
struct FxRateHttpError {
    status: StatusCode,
    code: usize,
    message: String,
    committed_revision: Option<i64>,
}

impl FxRateHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            committed_revision: None,
            status: StatusCode::BAD_REQUEST,
            code: 1522,
            message: message.into(),
        }
    }

    fn cursor() -> Self {
        Self {
            committed_revision: None,
            status: StatusCode::BAD_REQUEST,
            code: 1523,
            message: "FX fact cursor was not found".to_string(),
        }
    }

    fn not_found() -> Self {
        Self {
            committed_revision: None,
            status: StatusCode::NOT_FOUND,
            code: 1002,
            message: "FX fact was not found".to_string(),
        }
    }

    fn conflict(code: usize, message: impl Into<String>) -> Self {
        Self {
            committed_revision: None,
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            committed_revision: None,
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "FX rate operation failed".to_string(),
        }
    }

    fn unavailable() -> Self {
        Self {
            committed_revision: None,
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: 1526,
            message: "FX rate operation is temporarily unavailable".to_string(),
        }
    }
}

impl From<FxRateAdminError> for FxRateHttpError {
    fn from(error: FxRateAdminError) -> Self {
        match error {
            FxRateAdminError::CommittedSourceUnavailable { revision } => Self {
                committed_revision: Some(revision),
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: 1527,
                message: "FX source configuration committed; read current state before retrying"
                    .into(),
            },
            FxRateAdminError::AuditUnavailable(_) | FxRateAdminError::Persistence(_) => {
                Self::internal()
            }
            FxRateAdminError::Validation(message) => Self::validation(message),
            FxRateAdminError::RefreshInProgress => {
                Self::conflict(1525, "FX automatic refresh is already in progress")
            }
            FxRateAdminError::CursorNotFound => Self::cursor(),
            FxRateAdminError::ContentConflict => {
                Self::conflict(1524, "FX operation id was replayed with different content")
            }
            FxRateAdminError::SourceRevisionConflict { expected, actual } => Self::conflict(
                1524,
                format!("FX source revision conflict; expected {expected}, actual {actual}"),
            ),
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
        if let Some(revision) = self.committed_revision {
            return (self.status, Json(serde_json::json!({
                "code": self.code, "symbol": "FX_SOURCE_COMMITTED_FOLLOWUP_FAILED", "msg": self.message,
                "committed": true, "resource": { "type": "FX_SOURCE", "revision": revision },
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
    operation_id: String,
    base_currency: String,
    quote_currency: String,
    rate_picos: String,
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AutomaticFxSourceRequest {
    expected_revision: i64,
    enabled: bool,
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
    let operation_id = parse_canonical_operation_id(&request.operation_id)?;
    let base_currency = CurrencyCode::parse(&request.base_currency)
        .map_err(|_| FxRateHttpError::validation("base_currency is invalid"))?;
    let quote_currency = CurrencyCode::parse(&request.quote_currency)
        .map_err(|_| FxRateHttpError::validation("quote_currency is invalid"))?;
    let rate_picos = parse_rate_picos(&request.rate_picos)?;
    let reason = request.reason.trim().to_string();
    if !(1..=500).contains(&reason.chars().count()) {
        return Err(FxRateHttpError::validation(
            "reason must contain between 1 and 500 Unicode scalars after trimming",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .fx_rate
            .record_manual_audited(
                &actor,
                RecordManualFxRateCommand {
                    operation_id,
                    base_currency,
                    quote_currency,
                    rate_picos,
                    reason,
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
    if request.expected_revision < 0 {
        return Err(FxRateHttpError::validation(
            "expected_revision must be non-negative",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .fx_rate
            .configure_automatic_source_audited(
                &actor,
                ConfigureAutomaticFxSourceCommand {
                    expected_revision: request.expected_revision,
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
    let mut cursor_observed_at = None;
    let mut cursor_id = None;
    let mut limit = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        let slot = match key.as_ref() {
            "cursor_observed_at" => &mut cursor_observed_at,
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
    let cursor = match (cursor_observed_at, cursor_id) {
        (None, None) => None,
        (Some(observed_at), Some(id)) if observed_at >= 0 && id > 0 => {
            Some(FxRateFactCursor { observed_at, id })
        }
        _ => {
            return Err(FxRateHttpError::validation(
                "cursor_observed_at and cursor_id must be supplied together",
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

fn parse_canonical_operation_id(value: &str) -> Result<Uuid, FxRateHttpError> {
    let operation_id = Uuid::parse_str(value)
        .map_err(|_| FxRateHttpError::validation("operation_id must be a canonical UUID"))?;
    if operation_id.hyphenated().to_string() != value {
        return Err(FxRateHttpError::validation(
            "operation_id must be a canonical lowercase UUID",
        ));
    }
    Ok(operation_id)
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
