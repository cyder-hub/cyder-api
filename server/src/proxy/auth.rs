use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::http::HeaderMap;
use reqwest::header::AUTHORIZATION;

use super::{ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, error::ProxyLogLevel};
use crate::{
    database::api_key::{ApiKey, hash_api_key},
    service::{
        app_state::{AppState, AppStoreError},
        cache::types::{CacheApiKey, CacheModel, CacheProvider},
        request_evidence::{
            DiagnosticDetailV2, GovernanceDimensionV1, GovernanceFailedDetailV1,
            GovernanceFailureKindV1, GovernanceRejectedDetailV1, RequestEvidenceHandle,
        },
        runtime::{ApiKeyGovernanceAdmissionError, ApiKeyRequestLease},
    },
    utils::acl::{ACL_EVALUATOR, AclDecision},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiKeyPosition {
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

pub struct ApiKeyCheckResult {
    pub api_key: Arc<CacheApiKey>,
    pub position: ApiKeyPosition,
}

fn log_auth_request_accepted(protocol: &'static str, result: &ApiKeyCheckResult) {
    crate::debug_event!(
        "auth.request_accepted",
        protocol = protocol,
        api_key_id = result.api_key.id,
        source = result.position.as_str(),
    );
}

fn log_auth_request_rejected(
    protocol: &'static str,
    source: Option<&'static str>,
    proxy_error: &ProxyError,
) {
    match proxy_error.operator_log_level() {
        ProxyLogLevel::Debug => crate::debug_event!(
            "auth.request_rejected",
            protocol = protocol,
            error_code = proxy_error.code().as_str(),
            stage = proxy_error.stage().as_str(),
            response_visibility = proxy_error.response_visibility().as_str(),
            source = source,
        ),
        ProxyLogLevel::Error => crate::error_event!(
            "auth.request_rejected",
            protocol = protocol,
            error_code = proxy_error.code().as_str(),
            stage = proxy_error.stage().as_str(),
            response_visibility = proxy_error.response_visibility().as_str(),
            source = source,
        ),
    }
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
pub async fn authenticate_openai_request(
    headers: &HeaderMap,
    params: &HashMap<String, String>,
    app_state: &Arc<AppState>,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) =
        parse_token_from_request(headers, params).map_err(|err_msg| {
            let proxy_error = authentication_error(ProxyErrorCode::AuthenticationError, err_msg);
            log_auth_request_rejected("openai", None, &proxy_error);
            proxy_error
        })?;
    let result = check_system_api_key(app_state, &system_api_key_str, position).await;
    match &result {
        Ok(auth) => log_auth_request_accepted("openai", auth),
        Err(proxy_error) => log_auth_request_rejected("openai", None, proxy_error),
    }
    result
}

// Authenticates a Gemini-style request (X-Goog-Api-Key header or 'key' query param).
pub async fn authenticate_gemini_request(
    headers: &HeaderMap,
    params: &HashMap<String, String>,
    app_state: &Arc<AppState>,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) = match headers.get("X-Goog-Api-Key") {
        Some(header_value) => match header_value.to_str() {
            Ok(key) => (key.to_string(), ApiKeyPosition::XGoogApiKeyHeader),
            Err(_) => {
                let proxy_error = authentication_error(
                    ProxyErrorCode::AuthenticationError,
                    "Invalid characters in X-Goog-Api-Key header",
                );
                log_auth_request_rejected("gemini", Some("x-goog-api-key"), &proxy_error);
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
                log_auth_request_rejected("gemini", Some("key_or_x-goog-api-key"), &proxy_error);
                return Err(proxy_error);
            }
        },
    };
    let result = check_system_api_key(app_state, &system_api_key_str, position).await;
    match &result {
        Ok(auth) => log_auth_request_accepted("gemini", auth),
        Err(proxy_error) => log_auth_request_rejected("gemini", None, proxy_error),
    }
    result
}

// Authenticates an Anthropic-style request (x-api-key header).
pub async fn authenticate_anthropic_request(
    headers: &HeaderMap,
    app_state: &Arc<AppState>,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) =
        parse_anthropic_api_key_from_headers(headers).map_err(|err| {
            log_auth_request_rejected("anthropic", None, &err);
            err
        })?;
    let result = check_system_api_key(app_state, &system_api_key_str, position).await;
    match &result {
        Ok(auth) => log_auth_request_accepted("anthropic", auth),
        Err(proxy_error) => log_auth_request_rejected("anthropic", None, proxy_error),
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
        .api_key_governance
        .try_begin_api_key_request(api_key)
        .await
        .map_err(|error| api_key_governance_error_to_proxy_error(api_key, error))
}

pub async fn admit_api_key_request_with_evidence(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    evidence: &RequestEvidenceHandle,
) -> Result<Option<ApiKeyRequestLease>, ProxyError> {
    match app_state
        .api_key_governance
        .try_begin_api_key_request(api_key)
        .await
    {
        Ok(guard) => {
            record_governance_diagnostic(evidence, DiagnosticDetailV2::GovernanceAdmitted);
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

fn governance_diagnostic_detail(error: &ApiKeyGovernanceAdmissionError) -> DiagnosticDetailV2 {
    let rejected = match error {
        ApiKeyGovernanceAdmissionError::Internal(_) => {
            return DiagnosticDetailV2::GovernanceFailed(GovernanceFailedDetailV1 {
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
            currency: None,
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        ApiKeyGovernanceAdmissionError::ConcurrencyLimited { limit, current } => {
            GovernanceRejectedDetailV1 {
                dimension: GovernanceDimensionV1::Concurrency,
                limit: i64::from(*limit),
                observed: i64::from(*current),
                currency: None,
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
            currency: None,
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
            currency: None,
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
            currency: None,
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        ApiKeyGovernanceAdmissionError::DailyBudgetExceeded {
            currency,
            limit_nanos,
            current_nanos,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::DailyBudget,
            limit: *limit_nanos,
            observed: *current_nanos,
            currency: Some(currency.trim().to_ascii_uppercase()),
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        ApiKeyGovernanceAdmissionError::MonthlyBudgetExceeded {
            currency,
            limit_nanos,
            current_nanos,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::MonthlyBudget,
            limit: *limit_nanos,
            observed: *current_nanos,
            currency: Some(currency.trim().to_ascii_uppercase()),
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
    };
    DiagnosticDetailV2::GovernanceRejected(rejected)
}

fn record_governance_diagnostic(evidence: &RequestEvidenceHandle, detail: DiagnosticDetailV2) {
    let kind = detail.kind().as_str();
    match evidence.record_diagnostic(ExecutionStage::Governance, detail) {
        Ok(true) => {}
        Ok(false) => crate::warn_event!(
            "persistence.request_diagnostic_not_recorded",
            event_kind = kind,
            reason = "collector_rejected_or_full",
        ),
        Err(error) => crate::error_event!(
            "persistence.request_diagnostic_invalid",
            event_kind = kind,
            error = error.to_string(),
        ),
    }
}

fn api_key_governance_error_to_proxy_error(
    api_key: &CacheApiKey,
    error: ApiKeyGovernanceAdmissionError,
) -> ProxyError {
    match error {
        ApiKeyGovernanceAdmissionError::Internal(message) => {
            crate::error_event!(
                "auth.governance_state_error",
                api_key_id = api_key.id,
                error = message,
            );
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
        ApiKeyGovernanceAdmissionError::DailyBudgetExceeded {
            currency,
            limit_nanos,
            current_nanos,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::BudgetExhaustedError,
            format!(
                "API key '{}' exhausted daily budget {} {} (current={})",
                api_key.name, currency, limit_nanos, current_nanos
            ),
            retry_after,
        ),
        ApiKeyGovernanceAdmissionError::MonthlyBudgetExceeded {
            currency,
            limit_nanos,
            current_nanos,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::BudgetExhaustedError,
            format!(
                "API key '{}' exhausted monthly budget {} {} (current={})",
                api_key.name, currency, limit_nanos, current_nanos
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

pub fn parse_token_from_request(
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
pub async fn check_system_api_key(
    app_state: &AppState,
    key_str: &str,
    position: ApiKeyPosition,
) -> Result<ApiKeyCheckResult, ProxyError> {
    if key_str.starts_with("cyder-") {
        match app_state.catalog.get_api_key(key_str).await {
            Ok(Some(api_key)) => Ok(ApiKeyCheckResult { api_key, position }),
            Ok(None) => classify_missing_active_api_key(app_state, key_str).await,
            Err(AppStoreError::LockError(e)) => {
                crate::error_event!("auth.app_state_lock_error", error = e);
                Err(internal_error(
                    ExecutionStage::Authentication,
                    format!("Internal server error while checking API key: {e}"),
                ))
            }
            Err(e) => {
                crate::error_event!("auth.app_state_error", error = format!("{e:?}"));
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
    let key_hash = hash_api_key(key_str);
    let row = match ApiKey::get_by_hash(&app_state.database, &key_hash).await {
        Ok(row) => row,
        Err(crate::controller::BaseError::NotFound(_)) => {
            return Err(authentication_error(
                ProxyErrorCode::AuthenticationError,
                "api key invalid or not found",
            ));
        }
        Err(err) => {
            crate::error_event!(
                "auth.database_classification_error",
                error = format!("{err:?}")
            );
            return Err(internal_error(
                ExecutionStage::Authentication,
                format!("Internal server error while checking API key: {err:?}"),
            ));
        }
    };

    classify_inactive_api_key_row(&row)?;

    Err(authentication_error(
        ProxyErrorCode::AuthenticationError,
        "api key invalid or not found",
    ))
}

fn classify_inactive_api_key_row(row: &ApiKey) -> Result<(), ProxyError> {
    if !row.is_enabled {
        return Err(authentication_error(
            ProxyErrorCode::ApiKeyDisabledError,
            format!("API key '{}' is disabled", row.name),
        ));
    }

    if let Some(expires_at) = row.expires_at {
        if expires_at <= chrono::Utc::now().timestamp_millis() {
            return Err(authentication_error(
                ProxyErrorCode::ApiKeyExpiredError,
                format!("API key '{}' expired at {}", row.name, expires_at),
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        ApiKeyPosition, ProxyErrorCode, api_key_governance_error_to_proxy_error,
        check_system_api_key, classify_inactive_api_key_row, governance_diagnostic_detail,
        governance_error, parse_anthropic_api_key_from_headers,
    };
    use axum::http::{HeaderMap, HeaderValue, header::AUTHORIZATION};
    use chrono::Utc;
    use std::{sync::Arc, time::Duration};

    use crate::config::SecretEncryptionConfig;
    use crate::database::TestDatabase;
    use crate::database::api_key::{ApiKey, CreateApiKeyPayload};
    use crate::schema::enum_def::{Action, ExecutionStage};
    use crate::service::admin::AdminServices;
    use crate::service::app_state::create_test_app_state;
    use crate::service::secret_encryption::SecretEncryptionService;
    use crate::service::{
        cache::types::CacheApiKey,
        request_evidence::{
            DiagnosticCollectorV2, DiagnosticDetailV2, GovernanceDimensionV1, RequestRecordId,
        },
        runtime::ApiKeyGovernanceAdmissionError,
    };

    fn governance_cache_api_key() -> CacheApiKey {
        CacheApiKey {
            id: 42,
            api_key_hash: "hash".to_string(),
            key_prefix: "cyder-prefix".to_string(),
            key_last4: "1234".to_string(),
            name: "governed".to_string(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            budget_daily_nanos: None,
            budget_daily_currency: None,
            budget_monthly_nanos: None,
            budget_monthly_currency: None,
            acl_rules: vec![],
        }
    }

    fn persisted_api_key_payload(
        name: &str,
        is_enabled: bool,
        expires_at: Option<i64>,
    ) -> CreateApiKeyPayload {
        CreateApiKeyPayload {
            name: name.to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(is_enabled),
            expires_at,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            budget_daily_nanos: None,
            budget_daily_currency: None,
            budget_monthly_nanos: None,
            budget_monthly_currency: None,
            acl_rules: None,
        }
    }

    #[test]
    fn governance_reset_facts_map_to_proxy_hints_without_guessing_unknown_times() {
        let api_key = governance_cache_api_key();
        let rate_error = api_key_governance_error_to_proxy_error(
            &api_key,
            ApiKeyGovernanceAdmissionError::RateLimited {
                limit: 1,
                current: 1,
                retry_after: Duration::from_millis(1),
            },
        );
        assert_eq!(rate_error.code(), ProxyErrorCode::RateLimitError);
        assert_eq!(
            rate_error
                .response_hints()
                .retry_after()
                .map(|value| value.get()),
            Some(1)
        );

        let concurrency_error = api_key_governance_error_to_proxy_error(
            &api_key,
            ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
                limit: 1,
                current: 1,
            },
        );
        assert_eq!(
            concurrency_error.response_hints().retry_after(),
            None,
            "concurrency recovery depends on another request completing"
        );

        let acl_error = governance_error(ProxyErrorCode::PermissionError, "denied by ACL");
        assert_eq!(
            acl_error.response_hints().retry_after(),
            None,
            "ACL rejection is a configuration fact, not a recovery timer"
        );
    }

    #[test]
    fn governance_diagnostic_mapping_covers_all_dimensions_without_message_parsing() {
        let retry = Duration::from_millis(1_500);
        let cases = [
            (
                ApiKeyGovernanceAdmissionError::RateLimited {
                    limit: 10,
                    current: 11,
                    retry_after: retry,
                },
                GovernanceDimensionV1::Rpm,
                10,
                11,
                None,
                Some(1_500),
            ),
            (
                ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
                    limit: 2,
                    current: 2,
                },
                GovernanceDimensionV1::Concurrency,
                2,
                2,
                None,
                None,
            ),
            (
                ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
                    limit: 100,
                    current: 100,
                    retry_after: retry,
                },
                GovernanceDimensionV1::DailyRequests,
                100,
                100,
                None,
                Some(1_500),
            ),
            (
                ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
                    limit: 200,
                    current: 201,
                    retry_after: retry,
                },
                GovernanceDimensionV1::DailyTokens,
                200,
                201,
                None,
                Some(1_500),
            ),
            (
                ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
                    limit: 300,
                    current: 301,
                    retry_after: retry,
                },
                GovernanceDimensionV1::MonthlyTokens,
                300,
                301,
                None,
                Some(1_500),
            ),
            (
                ApiKeyGovernanceAdmissionError::DailyBudgetExceeded {
                    currency: " usd ".to_string(),
                    limit_nanos: 400,
                    current_nanos: 401,
                    retry_after: retry,
                },
                GovernanceDimensionV1::DailyBudget,
                400,
                401,
                Some("USD"),
                Some(1_500),
            ),
            (
                ApiKeyGovernanceAdmissionError::MonthlyBudgetExceeded {
                    currency: "eur".to_string(),
                    limit_nanos: 500,
                    current_nanos: 501,
                    retry_after: retry,
                },
                GovernanceDimensionV1::MonthlyBudget,
                500,
                501,
                Some("EUR"),
                Some(1_500),
            ),
        ];

        for (error, dimension, limit, observed, currency, retry_after_ms) in cases {
            let mapped = governance_diagnostic_detail(&error);
            let mut collector = DiagnosticCollectorV2::new(
                RequestRecordId::parse("a01cc9e5-12f7-45eb-a020-71a0b742fef0")
                    .expect("test request ID should be valid"),
            );
            assert!(
                collector
                    .try_record(ExecutionStage::Governance, 0, mapped.clone())
                    .expect("mapped governance detail should satisfy the sealed contract")
            );
            let DiagnosticDetailV2::GovernanceRejected(detail) = mapped else {
                panic!("admission rejection must map to GovernanceRejected")
            };
            assert_eq!(detail.dimension, dimension);
            assert_eq!(detail.limit, limit);
            assert_eq!(detail.observed, observed);
            assert_eq!(detail.currency.as_deref(), currency);
            assert_eq!(detail.retry_after_ms, retry_after_ms);
        }
    }

    #[test]
    fn governance_internal_failure_maps_to_stable_kind_without_raw_message() {
        const PRIVATE_MESSAGE: &str = "redis://secret@example.invalid/private";
        let detail = governance_diagnostic_detail(&ApiKeyGovernanceAdmissionError::Internal(
            PRIVATE_MESSAGE.to_string(),
        ));
        let mut collector = DiagnosticCollectorV2::new(
            RequestRecordId::parse("a01cc9e5-12f7-45eb-a020-71a0b742fef0")
                .expect("test request ID should be valid"),
        );
        assert!(
            collector
                .try_record(ExecutionStage::Governance, 0, detail.clone())
                .expect("mapped governance failure should satisfy the sealed contract")
        );

        assert!(matches!(detail, DiagnosticDetailV2::GovernanceFailed(_)));
        let serialized =
            serde_json::to_string(&detail).expect("diagnostic detail should serialize");
        assert!(!serialized.contains(PRIVATE_MESSAGE));
        assert!(serialized.contains("RUNTIME_STATE_UNAVAILABLE"));
    }

    #[test]
    fn proxy_auth_anthropic_prefers_x_api_key_over_authorization() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-api-key",
            HeaderValue::from_static("cyder-from-x-api-key"),
        );
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_static("Bearer cyder-from-authorization"),
        );

        let (key, position) = parse_anthropic_api_key_from_headers(&headers).unwrap();

        assert_eq!(key, "cyder-from-x-api-key");
        assert_eq!(position, ApiKeyPosition::XApiKeyHeader);
    }

    #[test]
    fn proxy_auth_anthropic_falls_back_to_authorization_header() {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_static("Bearer cyder-from-authorization"),
        );

        let (key, position) = parse_anthropic_api_key_from_headers(&headers).unwrap();

        assert_eq!(key, "cyder-from-authorization");
        assert_eq!(position, ApiKeyPosition::AuthorizationHeader);
    }

    #[test]
    fn proxy_auth_anthropic_rejects_invalid_authorization_scheme() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Basic abc"));

        let err = parse_anthropic_api_key_from_headers(&headers).unwrap_err();

        assert_eq!(err.code(), ProxyErrorCode::AuthenticationError);
    }

    #[test]
    fn proxy_auth_anthropic_requires_header_when_none_present() {
        let headers = HeaderMap::new();

        let err = parse_anthropic_api_key_from_headers(&headers).unwrap_err();

        assert_eq!(err.code(), ProxyErrorCode::AuthenticationError);
    }

    #[test]
    fn inactive_api_key_row_classifies_disabled_key() {
        let row = ApiKey {
            name: "disabled".to_string(),
            is_enabled: false,
            ..ApiKey::default()
        };

        let err = classify_inactive_api_key_row(&row).expect_err("disabled key should fail");

        assert_eq!(err.code(), ProxyErrorCode::ApiKeyDisabledError);
    }

    #[test]
    fn inactive_api_key_row_classifies_expired_key() {
        let row = ApiKey {
            name: "expired".to_string(),
            is_enabled: true,
            expires_at: Some(Utc::now().timestamp_millis() - 1),
            ..ApiKey::default()
        };

        let err = classify_inactive_api_key_row(&row).expect_err("expired key should fail");

        assert_eq!(err.code(), ProxyErrorCode::ApiKeyExpiredError);
    }

    #[tokio::test]
    async fn async_auth_cache_and_database_failure_contracts_are_stable() {
        let database =
            TestDatabase::new_sqlite_default("proxy-auth-async-database-contract.sqlite").await;
        (async {
            let active =
                ApiKey::create(&database, &persisted_api_key_payload("active", true, None))
                    .await
                    .expect("active api key should create");
            let disabled = ApiKey::create(
                &database,
                &persisted_api_key_payload("disabled", false, None),
            )
            .await
            .expect("disabled api key should create");
            let expired = ApiKey::create(
                &database,
                &persisted_api_key_payload(
                    "expired",
                    true,
                    Some(Utc::now().timestamp_millis() + 100),
                ),
            )
            .await
            .expect("expired api key should create");
            let deleted =
                ApiKey::create(&database, &persisted_api_key_payload("deleted", true, None))
                    .await
                    .expect("deleted api key should create");
            ApiKey::delete(&database, deleted.detail.id)
                .await
                .expect("api key should soft delete");

            tokio::time::sleep(Duration::from_millis(120)).await;

            let app_state = create_test_app_state(database.clone()).await;
            app_state.catalog.clear_cache().await;

            check_system_api_key(
                &app_state,
                &active.reveal.api_key,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .expect("cold active key should load through DatabaseRuntime");

            let disabled_error = check_system_api_key(
                &app_state,
                &disabled.reveal.api_key,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .err()
            .expect("disabled key should fail closed");
            assert_eq!(disabled_error.code(), ProxyErrorCode::ApiKeyDisabledError);

            let expired_error = check_system_api_key(
                &app_state,
                &expired.reveal.api_key,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .err()
            .expect("expired key should fail closed");
            assert_eq!(expired_error.code(), ProxyErrorCode::ApiKeyExpiredError);

            let deleted_error = check_system_api_key(
                &app_state,
                &deleted.reveal.api_key,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .err()
            .expect("deleted key should remain invalid");
            assert_eq!(deleted_error.code(), ProxyErrorCode::AuthenticationError);

            database
                .execute_sqlite_batch("ALTER TABLE api_key RENAME TO api_key_unavailable")
                .await
                .expect("api key table should become unavailable");

            check_system_api_key(
                &app_state,
                &active.reveal.api_key,
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .expect("warm active key must not be gated by database health");

            let unavailable_error = check_system_api_key(
                &app_state,
                "cyder-database-unavailable",
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .err()
            .expect("cold lookup should fail closed while database is unavailable");
            assert_eq!(unavailable_error.code(), ProxyErrorCode::ServerError);

            database
                .execute_sqlite_batch("ALTER TABLE api_key_unavailable RENAME TO api_key")
                .await
                .expect("api key table should recover");

            let recovered_error = check_system_api_key(
                &app_state,
                "cyder-database-unavailable",
                ApiKeyPosition::AuthorizationHeader,
            )
            .await
            .err()
            .expect("unknown key should be classified after recovery");
            assert_eq!(recovered_error.code(), ProxyErrorCode::AuthenticationError);
        })
        .await;
    }

    #[tokio::test]
    async fn proxy_auth_api_key_rotation_immediately_replaces_hash_authentication() {
        let database = TestDatabase::new_sqlite_default("proxy-api-key-rotation.sqlite").await;
        (async {
                let base = create_test_app_state(database.clone()).await;
                let config: SecretEncryptionConfig = serde_yaml::from_str(
                    "downstream_mode: one_time\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
                )
                .expect("one-time config should parse");
                let encryption = Arc::new(SecretEncryptionService::from_config(&config));
    let admin = Arc::new(AdminServices::new(
        Arc::clone(&base.catalog),
        Arc::clone(&encryption),
    ).await);
                let mut configured = (*base).clone();
                configured.admin = admin;
                configured.secret_encryption = encryption;
                let app_state = Arc::new(configured);

                let created = app_state
                    .admin
                    .api_key
                    .create_api_key(CreateApiKeyPayload {
                        name: "proxy-rotation".to_string(),
                        description: None,
                        default_action: Some(Action::Allow),
                        is_enabled: Some(true),
                        expires_at: None,
                        rate_limit_rpm: None,
                        max_concurrent_requests: None,
                        quota_daily_requests: None,
                        quota_daily_tokens: None,
                        quota_monthly_tokens: None,
                        budget_daily_nanos: None,
                        budget_daily_currency: None,
                        budget_monthly_nanos: None,
                        budget_monthly_currency: None,
                        acl_rules: None,
                    })
                    .await
                    .expect("proxy key should create");
                let old_secret = created.reveal.api_key;
                assert!(
                    check_system_api_key(
                        &app_state,
                        &old_secret,
                        ApiKeyPosition::AuthorizationHeader,
                    )
                    .await
                    .is_ok()
                );

                let rotated = app_state
                    .admin
                    .api_key
                    .rotate_api_key(created.detail.id)
                    .await
                    .expect("proxy key should rotate");
                let error = match check_system_api_key(
                    &app_state,
                    &old_secret,
                    ApiKeyPosition::AuthorizationHeader,
                )
                .await
                {
                    Err(error) => error,
                    Ok(_) => panic!("rotated API key must stop authenticating"),
                };
                assert_eq!(error.code(), ProxyErrorCode::AuthenticationError);
                assert!(
                    check_system_api_key(
                        &app_state,
                        &rotated.api_key,
                        ApiKeyPosition::AuthorizationHeader,
                    )
                    .await
                    .is_ok()
                );
            })
            .await;
    }
}
