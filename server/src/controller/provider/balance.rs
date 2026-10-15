use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::{HeaderMap, header::ORIGIN},
};
use serde::Deserialize;
use std::sync::Arc;

use crate::{
    controller::ManagerApiError,
    service::{
        app_state::AppState,
        provider_balance::{ProviderBalanceBatchResult, ProviderBalanceServiceError},
    },
    utils::HttpResult,
};

const SEC_FETCH_SITE: &str = "sec-fetch-site";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProviderBalancesQueryPayload {}

pub(super) async fn query(
    State(app_state): State<Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<ProviderBalancesQueryPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderBalanceBatchResult>, ManagerApiError> {
    let _ = super::provider_json_payload(payload)?;
    validate_browser_origin(&app_state, &headers)?;
    let result = app_state
        .provider_balance()
        .query_all(&app_state)
        .await
        .map_err(map_service_error)?;
    Ok(HttpResult::new(result))
}

fn validate_browser_origin(
    app_state: &AppState,
    headers: &HeaderMap,
) -> Result<(), ManagerApiError> {
    if headers
        .get(SEC_FETCH_SITE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value != "same-origin")
    {
        return Err(ManagerApiError::Forbidden(Some(
            "cross-origin Provider balance queries are not allowed".to_string(),
        )));
    }
    if let (Some(configured), Some(origin)) = (
        app_state.manager_auth_browser_origin(),
        headers.get(ORIGIN).and_then(|value| value.to_str().ok()),
    ) && origin != configured
    {
        return Err(ManagerApiError::Forbidden(Some(
            "cross-origin Provider balance queries are not allowed".to_string(),
        )));
    }
    Ok(())
}

fn map_service_error(error: ProviderBalanceServiceError) -> ManagerApiError {
    match error {
        ProviderBalanceServiceError::PreparationFailed => ManagerApiError::DatabaseFatal(None),
        ProviderBalanceServiceError::ShuttingDown => ManagerApiError::ProviderBalanceUnavailable,
    }
}
