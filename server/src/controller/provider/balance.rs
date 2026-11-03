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
pub(super) struct ProviderBalancesQueryPayload {
    provider_id: Option<i64>,
}

pub(super) async fn query(
    State(app_state): State<Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<ProviderBalancesQueryPayload>, JsonRejection>,
) -> Result<HttpResult<ProviderBalanceBatchResult>, ManagerApiError> {
    let Json(payload) = super::provider_json_payload(payload)?;
    if payload.provider_id.is_some_and(|id| id <= 0) {
        return Err(ManagerApiError::ParamInvalid(Some(
            "provider_id must be positive".into(),
        )));
    }
    let scope = payload
        .provider_id
        .map(cyder_database::provider::AllowanceQueryScope::Provider)
        .unwrap_or(cyder_database::provider::AllowanceQueryScope::All);
    validate_browser_origin(&app_state, &headers)?;
    let result = app_state
        .provider_balance()
        .query_allowances(&app_state, scope)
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
        ProviderBalanceServiceError::ProviderNotFound => ManagerApiError::NotFound(None),
        ProviderBalanceServiceError::PreparationFailed => ManagerApiError::DatabaseFatal(None),
        ProviderBalanceServiceError::ShuttingDown => ManagerApiError::ProviderBalanceUnavailable,
    }
}
