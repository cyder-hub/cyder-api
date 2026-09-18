use cyder_domain::request_evidence::{
    DiagnosticDetailV4, GovernanceDimensionV1, GovernanceFailedDetailV1, GovernanceFailureKindV1,
    GovernanceRejectedDetailV1,
};
use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::http::HeaderMap;
use reqwest::header::AUTHORIZATION;

use super::{ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, error::ProxyLogLevel};
use {
    crate::logging::RequestObservationContext,
    crate::service::{
        app_state::{AppState, AppStoreError},
        cache::types::{CacheApiKey, CacheModel, CacheProvider},
        request_evidence::RequestEvidenceHandle,
    },
    crate::utils::acl::{ACL_EVALUATOR, AclDecision},
    cyder_domain::api_key::{
        ApiKeyAuthenticationState, ApiKeyGovernanceAdmissionError, ApiKeyRequestLease,
    },
    cyder_domain::enums::DownstreamProtocol,
};

#[cfg(test)]
use cyder_domain::api_key::{ApiKey, classify_api_key_authentication};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApiKeyPosition {
    AuthorizationHeader,
    XGoogApiKeyHeader,
    XApiKeyHeader,
    KeyQuery,
}

impl ApiKeyPosition {
    fn as_str(self) -> &'static str {
        match self {
            Self::AuthorizationHeader => "authorization_header",
            Self::XGoogApiKeyHeader => "x-goog-api-key_header",
            Self::XApiKeyHeader => "x-api-key_header",
            Self::KeyQuery => "key_query",
        }
    }
}

pub(crate) struct ApiKeyCheckResult {
    pub api_key: Arc<CacheApiKey>,
    pub position: ApiKeyPosition,
}

fn log_auth_request_accepted(
    downstream_protocol: DownstreamProtocol,
    result: &ApiKeyCheckResult,
    observation: &RequestObservationContext,
) {
    let _ = observation.attach_api_key(result.api_key.id);
    crate::logging::log_structured_event(
        crate::logging::StructuredEventLevel::Debug,
        "auth.request_accepted",
        &[
            (
                "downstream_protocol",
                Some(crate::logging::downstream_protocol_name(downstream_protocol).to_string()),
            ),
            (
                "credential_position",
                Some(result.position.as_str().to_string()),
            ),
        ],
    );
}

fn log_auth_request_rejected(
    downstream_protocol: DownstreamProtocol,
    position: Option<ApiKeyPosition>,
    proxy_error: &ProxyError,
) {
    let level = match proxy_error.operator_log_level() {
        ProxyLogLevel::Debug => crate::logging::StructuredEventLevel::Debug,
        ProxyLogLevel::Error => crate::logging::StructuredEventLevel::Error,
    };
    crate::logging::log_structured_event(
        level,
        "auth.request_rejected",
        &[
            (
                "downstream_protocol",
                Some(crate::logging::downstream_protocol_name(downstream_protocol).to_string()),
            ),
            (
                "credential_position",
                position.map(|value| value.as_str().to_string()),
            ),
            ("error_code", Some(proxy_error.code().as_str().to_string())),
            ("stage", Some(proxy_error.stage().as_str().to_string())),
            (
                "response_visibility",
                Some(proxy_error.response_visibility().as_str().to_string()),
            ),
        ],
    );
}

fn authentication_error(code: ProxyErrorCode, message: impl Into<String>) -> ProxyError {
    let message = message.into();
    ProxyError::gateway(
        code,
        ExecutionStage::Authentication,
        ResponseVisibility::NotVisible,
        Some(message.clone()),
        message,
    )
}

fn governance_error(code: ProxyErrorCode, message: impl Into<String>) -> ProxyError {
    let message = message.into();
    ProxyError::gateway(
        code,
        ExecutionStage::Governance,
        ResponseVisibility::NotVisible,
        Some(message.clone()),
        message,
    )
}

fn governance_error_with_retry_after(
    code: ProxyErrorCode,
    message: impl Into<String>,
    retry_after: Duration,
) -> ProxyError {
    governance_error(code, message).with_retry_after(retry_after)
}

fn internal_error(stage: ExecutionStage, message: impl Into<String>) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ServerError,
        stage,
        ResponseVisibility::NotVisible,
        None,
        message,
    )
}

// Authenticates an OpenAI-style request (Bearer token or query param).
pub(super) async fn authenticate_openai_request(
    headers: &HeaderMap,
    params: &HashMap<String, String>,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) =
        parse_token_from_request(headers, params).map_err(|err_msg| {
            let proxy_error = authentication_error(ProxyErrorCode::AuthenticationError, err_msg);
            log_auth_request_rejected(downstream_protocol, None, &proxy_error);
            proxy_error
        })?;
    let result = check_system_api_key(app_state, &system_api_key_str, position).await;
    match &result {
        Ok(auth) => log_auth_request_accepted(downstream_protocol, auth, observation),
        Err(proxy_error) => {
            log_auth_request_rejected(downstream_protocol, Some(position), proxy_error)
        }
    }
    result
}

// Authenticates a Gemini-style request (X-Goog-Api-Key header or 'key' query param).
pub(super) async fn authenticate_gemini_request(
    headers: &HeaderMap,
    params: &HashMap<String, String>,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) = match headers.get("X-Goog-Api-Key") {
        Some(header_value) => match header_value.to_str() {
            Ok(key) => (key.to_string(), ApiKeyPosition::XGoogApiKeyHeader),
            Err(_) => {
                let proxy_error = authentication_error(
                    ProxyErrorCode::AuthenticationError,
                    "Invalid characters in X-Goog-Api-Key header",
                );
                log_auth_request_rejected(
                    downstream_protocol,
                    Some(ApiKeyPosition::XGoogApiKeyHeader),
                    &proxy_error,
                );
                return Err(proxy_error);
            }
        },
        None => match params.get("key") {
            Some(key) => (key.clone(), ApiKeyPosition::KeyQuery),
            None => {
                let proxy_error = authentication_error(
                    ProxyErrorCode::AuthenticationError,
                    "Missing API key. Provide it in 'X-Goog-Api-Key' header or 'key' query parameter.",
                );
                log_auth_request_rejected(downstream_protocol, None, &proxy_error);
                return Err(proxy_error);
            }
        },
    };
    let result = check_system_api_key(app_state, &system_api_key_str, position).await;
    match &result {
        Ok(auth) => log_auth_request_accepted(downstream_protocol, auth, observation),
        Err(proxy_error) => {
            log_auth_request_rejected(downstream_protocol, Some(position), proxy_error)
        }
    }
    result
}

// Authenticates an Anthropic-style request (x-api-key header).
pub(super) async fn authenticate_anthropic_request(
    headers: &HeaderMap,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) =
        parse_anthropic_api_key_from_headers(headers).map_err(|err| {
            log_auth_request_rejected(downstream_protocol, None, &err);
            err
        })?;
    let result = check_system_api_key(app_state, &system_api_key_str, position).await;
    match &result {
        Ok(auth) => log_auth_request_accepted(downstream_protocol, auth, observation),
        Err(proxy_error) => {
            log_auth_request_rejected(downstream_protocol, Some(position), proxy_error)
        }
    }
    result
}

// Checks if the request is allowed by the API key's embedded ACL snapshot.
pub(crate) fn evaluate_access_control(
    api_key: &CacheApiKey,
    provider: &CacheProvider,
    model: &CacheModel,
) -> AclDecision {
    ACL_EVALUATOR.evaluate(
        &api_key.name,
        &api_key.default_action,
        &api_key.acl_rules,
        provider.id,
        model.id,
    )
}

#[cfg(test)]
pub async fn admit_api_key_request(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
) -> Result<Option<ApiKeyRequestLease>, ProxyError> {
    app_state
        .api_key_governance()
        .try_begin_api_key_request(api_key)
        .await
        .map_err(|error| api_key_governance_error_to_proxy_error(api_key, error))
}

pub(super) async fn admit_api_key_request_with_evidence(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    evidence: &RequestEvidenceHandle,
) -> Result<Option<ApiKeyRequestLease>, ProxyError> {
    match app_state
        .api_key_governance()
        .try_begin_api_key_request(api_key)
        .await
    {
        Ok(guard) => {
            record_governance_diagnostic(evidence, DiagnosticDetailV4::GovernanceAdmitted);
            Ok(guard)
        }
        Err(error) => {
            record_governance_diagnostic(evidence, governance_diagnostic_detail(&error));
            Err(api_key_governance_error_to_proxy_error(api_key, error))
        }
    }
}

fn duration_millis_saturated(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn governance_diagnostic_detail(error: &ApiKeyGovernanceAdmissionError) -> DiagnosticDetailV4 {
    let rejected = match error {
        ApiKeyGovernanceAdmissionError::Internal(_) => {
            return DiagnosticDetailV4::GovernanceFailed(GovernanceFailedDetailV1 {
                failure: GovernanceFailureKindV1::RuntimeStateUnavailable,
            });
        }
        ApiKeyGovernanceAdmissionError::RateLimited {
            limit,
            current,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::Rpm,
            limit: i64::from(*limit),
            observed: i64::from(*current),
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        ApiKeyGovernanceAdmissionError::ConcurrencyLimited { limit, current } => {
            GovernanceRejectedDetailV1 {
                dimension: GovernanceDimensionV1::Concurrency,
                limit: i64::from(*limit),
                observed: i64::from(*current),
                retry_after_ms: None,
            }
        }
        ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
            limit,
            current,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::DailyRequests,
            limit: *limit,
            observed: *current,
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
            limit,
            current,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::DailyTokens,
            limit: *limit,
            observed: *current,
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
            limit,
            current,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::MonthlyTokens,
            limit: *limit,
            observed: *current,
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
    };
    DiagnosticDetailV4::GovernanceRejected(rejected)
}

fn record_governance_diagnostic(evidence: &RequestEvidenceHandle, detail: DiagnosticDetailV4) {
    let kind = detail.kind().as_str();
    match evidence.record_diagnostic(ExecutionStage::Governance, detail) {
        Ok(true) => {}
        Ok(false) => crate::warn_event!(
            "persistence.request_diagnostic_not_recorded",
            event_kind = kind,
            reason = "collector_rejected_or_full",
        ),
        Err(_error) => {
            crate::error_event!("persistence.request_diagnostic_invalid", event_kind = kind,)
        }
    }
}

fn api_key_governance_error_to_proxy_error(
    api_key: &CacheApiKey,
    error: ApiKeyGovernanceAdmissionError,
) -> ProxyError {
    match error {
        ApiKeyGovernanceAdmissionError::Internal(message) => {
            crate::error_event!("auth.governance_state_error", api_key_id = api_key.id,);
            internal_error(
                ExecutionStage::Governance,
                format!("Internal server error while evaluating API key governance: {message}"),
            )
        }
        ApiKeyGovernanceAdmissionError::RateLimited {
            limit,
            current,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::RateLimitError,
            format!(
                "API key '{}' exceeded rate_limit_rpm={} (current_window_requests={})",
                api_key.name, limit, current
            ),
            retry_after,
        ),
        ApiKeyGovernanceAdmissionError::ConcurrencyLimited { limit, current } => governance_error(
            ProxyErrorCode::ConcurrencyLimitError,
            format!(
                "API key '{}' exceeded max_concurrent_requests={} (current={})",
                api_key.name, limit, current
            ),
        ),
        ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
            limit,
            current,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::QuotaExhaustedError,
            format!(
                "API key '{}' exhausted daily request quota {} (current={})",
                api_key.name, limit, current
            ),
            retry_after,
        ),
        ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
            limit,
            current,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::QuotaExhaustedError,
            format!(
                "API key '{}' exhausted daily token quota {} (current={})",
                api_key.name, limit, current
            ),
            retry_after,
        ),
        ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
            limit,
            current,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::QuotaExhaustedError,
            format!(
                "API key '{}' exhausted monthly token quota {} (current={})",
                api_key.name, limit, current
            ),
            retry_after,
        ),
    }
}

const BEARER_PREFIX: &str = "Bearer ";

fn parse_anthropic_api_key_from_headers(
    headers: &HeaderMap,
) -> Result<(String, ApiKeyPosition), ProxyError> {
    if let Some(header_value) = headers.get("x-api-key") {
        return match header_value.to_str() {
            Ok(key) => Ok((key.to_string(), ApiKeyPosition::XApiKeyHeader)),
            Err(_) => Err(authentication_error(
                ProxyErrorCode::AuthenticationError,
                "Invalid characters in x-api-key header",
            )),
        };
    }

    match headers.get(AUTHORIZATION) {
        Some(header_value) => match header_value.to_str() {
            Ok(auth_str) => match auth_str.strip_prefix(BEARER_PREFIX) {
                Some(token) if !token.is_empty() => {
                    Ok((token.to_string(), ApiKeyPosition::AuthorizationHeader))
                }
                _ => Err(authentication_error(
                    ProxyErrorCode::AuthenticationError,
                    "Invalid Authorization header. Expected 'Bearer <api-key>'.",
                )),
            },
            Err(_) => Err(authentication_error(
                ProxyErrorCode::AuthenticationError,
                "Invalid characters in Authorization header",
            )),
        },
        None => Err(authentication_error(
            ProxyErrorCode::AuthenticationError,
            "Missing API key. Provide it in 'x-api-key' header or 'Authorization: Bearer <api-key>' header.",
        )),
    }
}

pub(super) fn parse_token_from_request(
    headers: &HeaderMap,
    params: &HashMap<String, String>,
) -> Result<(String, ApiKeyPosition), String> {
    if let Some(auth_header_value) = headers.get(AUTHORIZATION) {
        if let Ok(auth_str) = auth_header_value.to_str() {
            if let Some(token) = auth_str.strip_prefix(BEARER_PREFIX) {
                if !token.is_empty() && token != "raspberry" {
                    return Ok((token.to_string(), ApiKeyPosition::AuthorizationHeader));
                }
            }
        }
    }

    // Fallback to query parameter
    params
        .get("key")
        .cloned()
        .map(|key| (key, ApiKeyPosition::KeyQuery))
        .ok_or_else(|| {
            "Missing API key. Provide it in 'Authorization' header or 'key' query parameter."
                .to_string()
        })
}

// Checks system API key from AppState cache
pub(crate) async fn check_system_api_key(
    app_state: &AppState,
    key_str: &str,
    position: ApiKeyPosition,
) -> Result<ApiKeyCheckResult, ProxyError> {
    if key_str.starts_with("cyder-") {
        match app_state.catalog().get_api_key(key_str).await {
            Ok(Some(api_key)) => Ok(ApiKeyCheckResult { api_key, position }),
            Ok(None) => classify_missing_active_api_key(app_state, key_str).await,
            Err(AppStoreError::LockError(e)) => {
                crate::error_event!("auth.app_state_lock_error");
                Err(internal_error(
                    ExecutionStage::Authentication,
                    format!("Internal server error while checking API key: {e}"),
                ))
            }
            Err(e) => {
                crate::error_event!("auth.app_state_error");
                Err(internal_error(
                    ExecutionStage::Authentication,
                    format!("Internal server error while checking API key: {e:?}"),
                ))
            }
        }
    } else {
        Err(authentication_error(
            ProxyErrorCode::AuthenticationError,
            "Invalid api key format. Must start with 'cyder-'",
        ))
    }
}

async fn classify_missing_active_api_key(
    app_state: &AppState,
    key_str: &str,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let state = app_state
        .api_key_governance()
        .classify_api_key_secret(key_str)
        .await
        .map_err(|err| {
            crate::error_event!("auth.database_classification_error");
            internal_error(
                ExecutionStage::Authentication,
                format!("Internal server error while checking API key: {err:?}"),
            )
        })?;

    classify_api_key_authentication_state(state)?;

    Err(authentication_error(
        ProxyErrorCode::AuthenticationError,
        "api key invalid or not found",
    ))
}

#[cfg(test)]
fn classify_inactive_api_key_row(row: &ApiKey) -> Result<(), ProxyError> {
    classify_api_key_authentication_state(classify_api_key_authentication(
        row,
        chrono::Utc::now().timestamp_millis(),
    ))
}

fn classify_api_key_authentication_state(
    state: ApiKeyAuthenticationState,
) -> Result<(), ProxyError> {
    match state {
        ApiKeyAuthenticationState::Disabled { name } => Err(authentication_error(
            ProxyErrorCode::ApiKeyDisabledError,
            format!("API key '{name}' is disabled"),
        )),
        ApiKeyAuthenticationState::Expired { name, expires_at } => Err(authentication_error(
            ProxyErrorCode::ApiKeyExpiredError,
            format!("API key '{name}' expired at {expires_at}"),
        )),
        ApiKeyAuthenticationState::Active | ApiKeyAuthenticationState::InvalidOrDeleted => Ok(()),
    }
}

#[cfg(test)]
mod tests;
