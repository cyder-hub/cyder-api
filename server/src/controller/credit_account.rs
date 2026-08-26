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

use crate::{
    credit::{AccountCurrency, CreditAdjustmentOperation, CreditAmountError, ManagerAmountMicros},
    database::{
        credit_account::{CreditAccountRepositoryError, CreditTransactionCursor},
        credit_replenishment::{
            CreditReplenishmentPlanPayload, CreditReplenishmentRepositoryError,
        },
    },
    schema::enum_def::{CreditReplenishmentInterval, CreditReplenishmentMode},
    service::{
        admin::credit_account::{
            CreditAccountAdminError, CreditAccountDetailView, CreditAdjustmentResultView,
            CreditTransactionPageView,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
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
        match error {
            CreditAccountAdminError::MutationTask => Self::unavailable(),
            CreditAccountAdminError::Money(_) => Self::internal(),
            CreditAccountAdminError::CurrencyChangeInFlight(_) => Self::conflict(error.to_string()),
            CreditAccountAdminError::Runtime(_) => Self::unavailable(),
            CreditAccountAdminError::Account(error) => match error {
                CreditAccountRepositoryError::AccountNotFound(id) => {
                    Self::not_found(format!("credit account {id} was not found"))
                }
                CreditAccountRepositoryError::CursorNotFound => Self::cursor(),
                CreditAccountRepositoryError::OperationConflict(_)
                | CreditAccountRepositoryError::AccountRevisionConflict { .. }
                | CreditAccountRepositoryError::CurrencyChangeBlocked
                | CreditAccountRepositoryError::AccountClosed(_)
                | CreditAccountRepositoryError::Amount(CreditAmountError::ArithmeticOverflow) => {
                    Self::conflict(error.to_string())
                }
                CreditAccountRepositoryError::InvalidInput(_)
                | CreditAccountRepositoryError::Amount(_) => Self::validation(error.to_string()),
                CreditAccountRepositoryError::ApiKeyNotFound(_)
                | CreditAccountRepositoryError::AccountAlreadyExists(_)
                | CreditAccountRepositoryError::CycleConflict(_)
                | CreditAccountRepositoryError::SettlementConflict(_)
                | CreditAccountRepositoryError::CurrencyMismatch
                | CreditAccountRepositoryError::Integrity(_)
                | CreditAccountRepositoryError::Database { .. }
                | CreditAccountRepositoryError::Persistence(_) => Self::internal(),
                #[cfg(test)]
                CreditAccountRepositoryError::InjectedFailure => Self::internal(),
            },
            CreditAccountAdminError::Replenishment(error) => match error {
                CreditReplenishmentRepositoryError::Validation(_)
                | CreditReplenishmentRepositoryError::Amount(_)
                | CreditReplenishmentRepositoryError::Schedule(_) => {
                    Self::validation(error.to_string())
                }
                CreditReplenishmentRepositoryError::AccountNotFound(id)
                | CreditReplenishmentRepositoryError::PlanNotFound(id) => {
                    Self::not_found(format!("credit account or plan {id} was not found"))
                }
                CreditReplenishmentRepositoryError::AccountClosed(_)
                | CreditReplenishmentRepositoryError::RevisionConflict { .. }
                | CreditReplenishmentRepositoryError::AlreadyDisabled => {
                    Self::conflict(error.to_string())
                }
                CreditReplenishmentRepositoryError::Integrity(_)
                | CreditReplenishmentRepositoryError::PlanIdNotFound(_)
                | CreditReplenishmentRepositoryError::Database { .. }
                | CreditReplenishmentRepositoryError::Persistence(_) => Self::internal(),
                #[cfg(test)]
                CreditReplenishmentRepositoryError::InjectedFailure => Self::internal(),
            },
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
        app_state.admin.credit_account.get_account(id).await?,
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
            .admin
            .credit_account
            .list_transactions(id, cursor, limit)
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
            .admin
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
            .admin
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
            .admin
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
            .admin
            .credit_account
            .disable_plan(id, request.expected_revision)
            .await?,
    ))
}

fn parse_operation_id(value: &str) -> Result<Uuid, CreditAccountHttpError> {
    let operation_id = Uuid::parse_str(value)
        .map_err(|_| CreditAccountHttpError::validation("operation_id must be a canonical UUID"))?;
    if operation_id.hyphenated().to_string() != value {
        return Err(CreditAccountHttpError::validation(
            "operation_id must be a canonical lowercase UUID",
        ));
    }
    Ok(operation_id)
}

fn parse_transaction_query(
    raw_query: Option<&str>,
) -> Result<(Option<CreditTransactionCursor>, usize), CreditAccountHttpError> {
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
            Some(CreditTransactionCursor { created_at, id })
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

pub fn create_credit_account_router() -> StateRouter {
    create_state_router().nest(
        "/credit-accounts",
        create_state_router()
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
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request},
    };
    use serde_json::json;
    use tower::ServiceExt;

    use super::*;
    use crate::{
        database::{
            TestDatabase,
            api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
        },
        schema::enum_def::Action,
        service::app_state::create_test_app_state,
    };

    async fn send_direct(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let body = if let Some(body) = body {
            builder = builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&body).unwrap())
        } else {
            Body::empty()
        };
        let response = create_credit_account_router()
            .with_state(Arc::clone(app_state))
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, body)
    }

    fn key_payload() -> CreateApiKeyPayload {
        CreateApiKeyPayload {
            name: "credit-controller".to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload {
                currency_code: AccountCurrency::Cny,
                opening_balance_micros: 0,
                replenishment_plan: RequiredNullable(None),
            },
        }
    }

    #[test]
    fn credit_command_and_cursor_parsers_are_strict() {
        assert!(parse_operation_id("018f4f52-b6a1-7b5d-b5a1-010203040511").is_ok());
        assert!(parse_operation_id("018F4F52-B6A1-7B5D-B5A1-010203040511").is_err());
        assert_eq!(parse_transaction_query(None).unwrap(), (None, 50));
        assert!(parse_transaction_query(Some("limit=200")).is_ok());
        assert!(parse_transaction_query(Some("limit=201")).is_err());
        assert!(parse_transaction_query(Some("cursor_id=1")).is_err());
        assert!(parse_transaction_query(Some("x=1")).is_err());

        assert!(
            serde_json::from_value::<ExpectedRevisionRequest>(json!({
                "expected_revision": 1
            }))
            .is_ok()
        );
        assert!(
            serde_json::from_value::<ExpectedRevisionRequest>(json!({
                "expected_revision": 1,
                "extra": true
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn credit_controller_adjustment_plan_currency_cursor_and_errors_work() {
        let database = TestDatabase::new_sqlite_default("r76-credit-controller.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let created = app_state
            .admin
            .api_key
            .create_api_key(key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;

        let (status, body) = send_direct(
            &app_state,
            Method::GET,
            &format!("/credit-accounts/{account_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["available_amount_micros"], 0);
        assert_eq!(body["data"]["in_flight_count"], 0);
        assert!(
            body["data"]["replenishment_timezone"]
                .as_str()
                .is_some_and(|timezone| !timezone.is_empty())
        );

        let operation_id = "018f4f52-b6a1-7b5d-b5a1-010203040711";
        let adjustment = json!({
            "operation_id": operation_id,
            "operation": "DEDUCT",
            "amount_micros": 7,
            "reason": " controlled negative balance "
        });
        let (status, adjusted) = send_direct(
            &app_state,
            Method::POST,
            &format!("/credit-accounts/{account_id}/adjustments"),
            Some(adjustment.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{adjusted}");
        assert_eq!(adjusted["data"]["created"], true);
        assert_eq!(adjusted["data"]["account"]["available_amount_micros"], -7);
        let (status, replay) = send_direct(
            &app_state,
            Method::POST,
            &format!("/credit-accounts/{account_id}/adjustments"),
            Some(adjustment),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert_eq!(replay["data"]["created"], false);

        let (status, page) = send_direct(
            &app_state,
            Method::GET,
            &format!("/credit-accounts/{account_id}/transactions?limit=1"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["data"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["data"]["items"][0]["amount_micros"], -7);
        assert!(page["data"]["items"][0]["request_id"].is_null());

        let (status, invalid) = send_direct(
            &app_state,
            Method::POST,
            &format!("/credit-accounts/{account_id}/adjustments"),
            Some(json!({
                "operation_id": operation_id,
                "operation": "ADD",
                "amount_micros": 1,
                "reason": "x",
                "unknown": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
        assert_eq!(invalid["code"], 1527);

        let (status, plan) = send_direct(
            &app_state,
            Method::PUT,
            &format!("/credit-accounts/{account_id}/replenishment-plan"),
            Some(json!({
                "expected_revision": 0,
                "mode": "TOP_UP_TO",
                "interval": "DAILY",
                "grant_amount_micros": null,
                "cap_amount_micros": null,
                "target_amount_micros": 50
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["data"]["replenishment_plan"]["revision"], 1);

        let (status, conflict) = send_direct(
            &app_state,
            Method::PUT,
            &format!("/credit-accounts/{account_id}/currency"),
            Some(json!({ "expected_revision": 0, "currency_code": "USD" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
        assert_eq!(conflict["code"], 1529);

        let (status, disabled) = send_direct(
            &app_state,
            Method::DELETE,
            &format!("/credit-accounts/{account_id}/replenishment-plan"),
            Some(json!({ "expected_revision": 1 })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{disabled}");
        assert_eq!(disabled["data"]["replenishment_plan"]["enabled"], false);
    }

    #[test]
    fn credit_account_openapi_matches_routes_strict_dtos_errors_and_no_store() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-credit-account.openapi.yaml"
        ))
        .expect("credit account OpenAPI should parse");
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(
            document["x-cyder-default-cache-control"].as_str(),
            Some("no-store")
        );
        for (path, method) in [
            ("/ai/manager/api/credit-accounts/{id}", "get"),
            ("/ai/manager/api/credit-accounts/{id}/transactions", "get"),
            ("/ai/manager/api/credit-accounts/{id}/adjustments", "post"),
            ("/ai/manager/api/credit-accounts/{id}/currency", "put"),
            (
                "/ai/manager/api/credit-accounts/{id}/replenishment-plan",
                "put",
            ),
            (
                "/ai/manager/api/credit-accounts/{id}/replenishment-plan",
                "delete",
            ),
        ] {
            let operation = &document["paths"][path][method];
            assert!(operation.is_mapping(), "missing {method} {path}");
            assert!(operation["x-cyder-error-codes"].is_sequence());
            let response_ref = operation["responses"]["200"]["$ref"]
                .as_str()
                .expect("success response ref");
            let response_name = response_ref
                .strip_prefix("#/components/responses/")
                .expect("local response ref");
            assert_eq!(
                document["components"]["responses"][response_name]["headers"]
                    ["Cache-Control"]["$ref"]
                    .as_str(),
                Some("#/components/headers/NoStore")
            );
        }
        assert_eq!(
            document["components"]["schemas"]["ExpectedRevisionRequest"]["additionalProperties"]
                .as_bool(),
            Some(false)
        );
        assert_eq!(
            document["components"]["schemas"]["CreditAdjustmentRequest"]
                ["properties"]["amount_micros"]["maximum"]
                .as_i64(),
            Some(crate::credit::MAX_MANAGER_AMOUNT_MICROS)
        );
        let detail_required = document["components"]["schemas"]["CreditAccountDetail"]["allOf"][1]
            ["required"]
            .as_sequence()
            .expect("credit account detail required fields");
        assert!(
            detail_required
                .iter()
                .any(|field| { field.as_str() == Some("replenishment_timezone") })
        );
        let transaction_required =
            document["components"]["schemas"]["CreditTransaction"]["required"]
                .as_sequence()
                .expect("credit transaction required fields");
        assert!(
            transaction_required
                .iter()
                .any(|field| { field.as_str() == Some("request_id") })
        );
        let codes = document["components"]["schemas"]["ManagerError"]["properties"]["code"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_u64)
            .collect::<Vec<_>>();
        for code in [1527, 1528, 1529, 1530, 1531] {
            assert!(codes.contains(&code));
        }
    }
}
