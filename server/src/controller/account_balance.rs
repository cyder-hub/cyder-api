use std::sync::Arc;

use axum::{
    Json,
    extract::{RawQuery, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Serialize;
use serde_json::value::RawValue;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::service::{
    account_balance::{AccountBalanceError, AccountBalanceView},
    app_state::{AppState, StateRouter, create_state_router},
};

#[derive(Debug, Serialize)]
struct AccountBalanceResponse {
    balance: String,
    balance_number: Box<RawValue>,
    currency: cyder_domain::credit::AccountCurrency,
}

impl TryFrom<AccountBalanceView> for AccountBalanceResponse {
    type Error = AccountBalanceHttpError;

    fn try_from(view: AccountBalanceView) -> Result<Self, Self::Error> {
        let balance_number = RawValue::from_string(view.balance.clone())
            .map_err(|_| AccountBalanceHttpError::service_unavailable())?;
        Ok(Self {
            balance: view.balance,
            balance_number,
            currency: view.currency,
        })
    }
}

#[derive(Debug)]
struct AccountBalanceHttpError {
    status: StatusCode,
    code: &'static str,
    message: &'static str,
}

impl AccountBalanceHttpError {
    const fn invalid_request() -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "INVALID_REQUEST",
            message: "account balance does not accept query parameters",
        }
    }

    const fn invalid_api_key() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code: "INVALID_API_KEY",
            message: "API key is invalid",
        }
    }

    const fn api_key_disabled() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "API_KEY_DISABLED",
            message: "API key is disabled",
        }
    }

    const fn api_key_expired() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "API_KEY_EXPIRED",
            message: "API key is expired",
        }
    }

    const fn account_unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "ACCOUNT_UNAVAILABLE",
            message: "account balance is unavailable",
        }
    }

    const fn service_unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "SERVICE_UNAVAILABLE",
            message: "account balance service is unavailable",
        }
    }
}

impl From<AccountBalanceError> for AccountBalanceHttpError {
    fn from(error: AccountBalanceError) -> Self {
        match error {
            AccountBalanceError::InvalidApiKey => Self::invalid_api_key(),
            AccountBalanceError::ApiKeyDisabled => Self::api_key_disabled(),
            AccountBalanceError::ApiKeyExpired => Self::api_key_expired(),
            AccountBalanceError::AccountUnavailable => Self::account_unavailable(),
            AccountBalanceError::ServiceUnavailable => Self::service_unavailable(),
        }
    }
}

impl IntoResponse for AccountBalanceHttpError {
    fn into_response(self) -> Response {
        let mut response = (
            self.status,
            Json(serde_json::json!({
                "error": {
                    "code": self.code,
                    "message": self.message,
                }
            })),
        )
            .into_response();
        if self.status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}

pub(super) fn create_account_balance_router() -> StateRouter {
    create_state_router()
        .route("/account/balance", get(account_balance))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

async fn account_balance(
    State(app_state): State<Arc<AppState>>,
    headers: HeaderMap,
    RawQuery(raw_query): RawQuery,
) -> Result<Json<AccountBalanceResponse>, AccountBalanceHttpError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(AccountBalanceHttpError::invalid_request());
    }
    let api_key =
        bearer_candidate(&headers).ok_or_else(AccountBalanceHttpError::invalid_api_key)?;
    let view = app_state
        .account_balance()
        .query(&app_state, api_key)
        .await
        .map_err(AccountBalanceHttpError::from)?;
    Ok(Json(AccountBalanceResponse::try_from(view)?))
}

fn bearer_candidate(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let value = value.to_str().ok()?;
    let mut tokens = value.split_ascii_whitespace();
    let scheme = tokens.next()?;
    let candidate = tokens.next()?;
    if tokens.next().is_some() || !scheme.eq_ignore_ascii_case("bearer") || candidate.is_empty() {
        return None;
    }
    Some(candidate)
}

#[cfg(test)]
mod tests;
