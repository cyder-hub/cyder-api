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
        admin::credit_account::{
            CreditAccountAdminError, CreditAccountAdminFailure, CreditAccountDetailView,
            CreditAdjustmentResultView, CreditConsumptionQueryRequest,
            CreditConsumptionQueryResponse, CreditTransactionPageCursor, CreditTransactionPageView,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    crate::utils::HttpResult,
    cyder_domain::credit::{
        AccountCurrency, CreditAdjustmentOperation, CreditReplenishmentPlanPayload,
        ManagerAmountMicros, parse_credit_operation_id,
    },
    cyder_domain::enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
};

const DEFAULT_TRANSACTION_LIMIT: usize = 50;
const MAX_TRANSACTION_LIMIT: usize = 200;

#[derive(Debug)]
struct CreditAccountHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl CreditAccountHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1527,
            message: message.into(),
        }
    }

    fn cursor() -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1528,
            message: "credit transaction cursor was not found".to_string(),
        }
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: 1529,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: 1530,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "credit account operation failed".to_string(),
        }
    }

    fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: 1531,
            message: "credit account mutation is temporarily unavailable".to_string(),
        }
    }
}

impl From<CreditAccountAdminError> for CreditAccountHttpError {
    fn from(error: CreditAccountAdminError) -> Self {
        match error.failure() {
            CreditAccountAdminFailure::Validation(message) => Self::validation(message),
            CreditAccountAdminFailure::CursorNotFound => Self::cursor(),
            CreditAccountAdminFailure::Conflict(message) => Self::conflict(message),
            CreditAccountAdminFailure::NotFound(message) => Self::not_found(message),
            CreditAccountAdminFailure::Unavailable => Self::unavailable(),
            CreditAccountAdminFailure::Internal => Self::internal(),
        }
    }
}

impl IntoResponse for CreditAccountHttpError {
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdjustmentRequest {
    operation_id: String,
    operation: CreditAdjustmentOperation,
    amount_micros: i64,
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrencyRequest {
    expected_revision: i64,
    currency_code: AccountCurrency,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplenishmentPlanRequest {
    expected_revision: i64,
    mode: CreditReplenishmentMode,
    interval: CreditReplenishmentInterval,
    grant_amount_micros: Option<i64>,
    cap_amount_micros: Option<i64>,
    target_amount_micros: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedRevisionRequest {
    expected_revision: i64,
}

fn json_payload<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, CreditAccountHttpError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|error| CreditAccountHttpError::validation(format!("invalid JSON body: {error}")))
}

async fn get_credit_account(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<CreditAccountDetailView>, CreditAccountHttpError> {
    Ok(HttpResult::new(
        app_state.admin().credit_account.get_account(id).await?,
    ))
}

async fn list_credit_transactions(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<CreditTransactionPageView>, CreditAccountHttpError> {
    let (cursor, limit) = parse_transaction_query(raw_query.as_deref())?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .credit_account
            .list_transactions(id, cursor, limit)
            .await?,
    ))
}

async fn query_credit_consumption(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreditConsumptionQueryRequest>, JsonRejection>,
) -> Result<HttpResult<CreditConsumptionQueryResponse>, CreditAccountHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .credit_account
            .query_consumption(request, app_state.cost_analysis_timezone())
            .await?,
    ))
}

async fn adjust_credit_account(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<AdjustmentRequest>, JsonRejection>,
) -> Result<HttpResult<CreditAdjustmentResultView>, CreditAccountHttpError> {
    let request = json_payload(payload)?;
    let operation_id = parse_operation_id(&request.operation_id)?;
    let amount = ManagerAmountMicros::try_new(request.amount_micros)
        .map_err(|error| CreditAccountHttpError::validation(error.to_string()))?;
    if request.operation != CreditAdjustmentOperation::SetTo && request.amount_micros == 0 {
        return Err(CreditAccountHttpError::validation(
            "ADD and DEDUCT require a positive amount_micros",
        ));
    }
    let reason = request.reason.trim().to_string();
    if !(1..=500).contains(&reason.chars().count()) {
        return Err(CreditAccountHttpError::validation(
            "reason must contain 1 to 500 Unicode scalar values after trimming",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .credit_account
            .adjust(id, operation_id, request.operation, amount, reason)
            .await?,
    ))
}

async fn change_credit_currency(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<CurrencyRequest>, JsonRejection>,
) -> Result<HttpResult<CreditAccountDetailView>, CreditAccountHttpError> {
    let request = json_payload(payload)?;
    if request.expected_revision < 0 {
        return Err(CreditAccountHttpError::validation(
            "expected_revision must be non-negative",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .credit_account
            .change_currency(id, request.currency_code, request.expected_revision)
            .await?,
    ))
}

async fn replace_replenishment_plan(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<ReplenishmentPlanRequest>, JsonRejection>,
) -> Result<HttpResult<CreditAccountDetailView>, CreditAccountHttpError> {
    let request = json_payload(payload)?;
    if request.expected_revision < 0 {
        return Err(CreditAccountHttpError::validation(
            "expected_revision must be non-negative",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .credit_account
            .replace_plan(
                id,
                request.expected_revision,
                CreditReplenishmentPlanPayload {
                    mode: request.mode,
                    interval: request.interval,
                    grant_amount_micros: request.grant_amount_micros,
                    cap_amount_micros: request.cap_amount_micros,
                    target_amount_micros: request.target_amount_micros,
                },
            )
            .await?,
    ))
}

async fn disable_replenishment_plan(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<ExpectedRevisionRequest>, JsonRejection>,
) -> Result<HttpResult<CreditAccountDetailView>, CreditAccountHttpError> {
    let request = json_payload(payload)?;
    if request.expected_revision <= 0 {
        return Err(CreditAccountHttpError::validation(
            "expected_revision must be positive",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .credit_account
            .disable_plan(id, request.expected_revision)
            .await?,
    ))
}

fn parse_operation_id(value: &str) -> Result<Uuid, CreditAccountHttpError> {
    parse_credit_operation_id(value).map_err(|_| {
        CreditAccountHttpError::validation(
            "operation_id must be a canonical lowercase hyphenated UUID",
        )
    })
}

fn parse_transaction_query(
    raw_query: Option<&str>,
) -> Result<(Option<CreditTransactionPageCursor>, usize), CreditAccountHttpError> {
    let mut cursor_created_at = None;
    let mut cursor_id = None;
    let mut limit = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        match key.as_ref() {
            "cursor_created_at" if cursor_created_at.is_none() => {
                cursor_created_at = Some(value.parse::<i64>().map_err(|_| {
                    CreditAccountHttpError::validation("cursor_created_at is invalid")
                })?);
            }
            "cursor_id" if cursor_id.is_none() => {
                cursor_id = Some(
                    value
                        .parse::<i64>()
                        .map_err(|_| CreditAccountHttpError::validation("cursor_id is invalid"))?,
                );
            }
            "limit" if limit.is_none() => {
                limit = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| CreditAccountHttpError::validation("limit is invalid"))?,
                );
            }
            "cursor_created_at" | "cursor_id" | "limit" => {
                return Err(CreditAccountHttpError::validation(
                    "credit transaction query contains a repeated parameter",
                ));
            }
            _ => {
                return Err(CreditAccountHttpError::validation(
                    "credit transaction query contains an unknown parameter",
                ));
            }
        }
    }
    let cursor = match (cursor_created_at, cursor_id) {
        (None, None) => None,
        (Some(created_at), Some(id)) if created_at >= 0 && id > 0 => {
            Some(CreditTransactionPageCursor { created_at, id })
        }
        _ => {
            return Err(CreditAccountHttpError::validation(
                "cursor_created_at and cursor_id must be supplied together",
            ));
        }
    };
    let limit = limit.unwrap_or(DEFAULT_TRANSACTION_LIMIT);
    if !(1..=MAX_TRANSACTION_LIMIT).contains(&limit) {
        return Err(CreditAccountHttpError::validation(
            "limit must be between 1 and 200",
        ));
    }
    Ok((cursor, limit))
}

pub(super) fn create_credit_account_router() -> StateRouter {
    create_state_router().nest(
        "/credit-accounts",
        create_state_router()
            .route("/consumption/query", post(query_credit_consumption))
            .route("/{id}", get(get_credit_account))
            .route("/{id}/transactions", get(list_credit_transactions))
            .route("/{id}/adjustments", post(adjust_credit_account))
            .route("/{id}/currency", axum::routing::put(change_credit_currency))
            .route(
                "/{id}/replenishment-plan",
                axum::routing::put(replace_replenishment_plan).delete(disable_replenishment_plan),
            )
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests;
