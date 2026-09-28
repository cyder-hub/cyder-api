use cyder_domain::request_evidence::{
    DiagnosticDetailV5, GovernanceDimensionV1, GovernanceFailedDetailV1, GovernanceFailureKindV1,
    GovernanceRejectedDetailV1,
};
use std::{sync::Arc, time::Duration};

use axum::http::HeaderMap;
use cyder_database::{api_key::ApiKeyRepository, user::UserKeyRepository};
use cyder_domain::user::{UserGovernanceAdmissionError, UserIdentity, UserKeyOwnership};
use reqwest::header::AUTHORIZATION;

use super::request_query::ProxyQuery;
use super::{ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, error::ProxyLogLevel};
use {
    crate::logging::RequestObservationContext,
    crate::service::{
        app_state::{AppState, AppStoreError},
        cache::types::{CacheApiKey, CacheModel, CacheProvider},
        request_evidence::RequestEvidenceHandle,
        runtime::user_governance::UserRequestLeaseGuard,
    },
    crate::utils::acl::{ACL_EVALUATOR, AclDecision},
    cyder_domain::api_key::{
        ApiKeyAuthenticationState, ApiKeyGovernanceAdmissionError, ApiKeyRequestLease,
        classify_api_key_authentication, hash_api_key,
    },
    cyder_domain::enums::DownstreamProtocol,
};

#[cfg(test)]
use cyder_domain::api_key::ApiKey;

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
    pub user_identity: Option<UserIdentity>,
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

async fn authenticate_proxy_request(
    headers: &HeaderMap,
    params: &ProxyQuery,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let (system_api_key_str, position) =
        extract_proxy_api_key(downstream_protocol, headers, params).map_err(|error| {
            log_auth_request_rejected(downstream_protocol, None, &error);
            error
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

pub(super) async fn authenticate_openai_request(
    headers: &HeaderMap,
    params: &ProxyQuery,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    authenticate_proxy_request(headers, params, app_state, observation, downstream_protocol).await
}

pub(super) async fn authenticate_gemini_request(
    headers: &HeaderMap,
    params: &ProxyQuery,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    authenticate_proxy_request(headers, params, app_state, observation, downstream_protocol).await
}

pub(super) async fn authenticate_anthropic_request(
    headers: &HeaderMap,
    params: &ProxyQuery,
    app_state: &Arc<AppState>,
    observation: &RequestObservationContext,
    downstream_protocol: DownstreamProtocol,
) -> Result<ApiKeyCheckResult, ProxyError> {
    authenticate_proxy_request(headers, params, app_state, observation, downstream_protocol).await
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

pub async fn admit_api_key_request(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
) -> Result<UserRequestLeaseGuard, ProxyError> {
    let ownership = authenticated_user_ownership(app_state, api_key).await?;
    app_state
        .user_governance()
        .begin_guard(ownership)
        .await
        .map_err(|error| user_governance_error_to_proxy_error(api_key, error))
}

pub(super) async fn admit_api_key_request_with_evidence(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    evidence: &RequestEvidenceHandle,
) -> Result<UserRequestLeaseGuard, ProxyError> {
    let ownership = authenticated_user_ownership(app_state, api_key).await?;
    match app_state.user_governance().begin_guard(ownership).await {
        Ok(guard) => {
            record_governance_diagnostic(evidence, DiagnosticDetailV5::GovernanceAdmitted);
            Ok(guard)
        }
        Err(error) => {
            record_governance_diagnostic(evidence, user_governance_diagnostic_detail(&error));
            Err(user_governance_error_to_proxy_error(api_key, error))
        }
    }
}

async fn authenticated_user_ownership(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
) -> Result<UserKeyOwnership, ProxyError> {
    let current = UserKeyRepository::get_by_hash(app_state.database(), &api_key.api_key_hash)
        .await
        .map_err(|error| {
            internal_error(
                ExecutionStage::Authentication,
                format!("failed to resolve Key owner: {error}"),
            )
        })?
        .filter(|current| current.id == api_key.id)
        .ok_or_else(|| {
            authentication_error(
                ProxyErrorCode::AuthenticationError,
                "API key credential is no longer active",
            )
        })?;
    let now = chrono::Utc::now().timestamp_millis();
    if !current.is_enabled {
        return Err(authentication_error(
            ProxyErrorCode::ApiKeyDisabledError,
            format!("API key '{}' is disabled", current.name),
        ));
    }
    if current
        .expires_at
        .is_some_and(|expires_at| expires_at <= now)
    {
        return Err(authentication_error(
            ProxyErrorCode::ApiKeyExpiredError,
            format!("API key '{}' has expired", current.name),
        ));
    }
    UserKeyOwnership::try_new(current.user_id, current.id).map_err(|error| {
        internal_error(
            ExecutionStage::Authentication,
            format!("invalid Key ownership: {error}"),
        )
    })
}

fn user_governance_diagnostic_detail(error: &UserGovernanceAdmissionError) -> DiagnosticDetailV5 {
    let rejected = match error {
        UserGovernanceAdmissionError::Disabled => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::UserEnabled,
            limit: 1,
            observed: 0,
            retry_after_ms: None,
        },
        UserGovernanceAdmissionError::RateLimited {
            limit,
            current,
            retry_after,
        } => GovernanceRejectedDetailV1 {
            dimension: GovernanceDimensionV1::Rpm,
            limit: i64::from(*limit),
            observed: i64::from(*current),
            retry_after_ms: Some(duration_millis_saturated(*retry_after)),
        },
        UserGovernanceAdmissionError::ConcurrencyLimited { limit, current } => {
            GovernanceRejectedDetailV1 {
                dimension: GovernanceDimensionV1::Concurrency,
                limit: i64::from(*limit),
                observed: i64::from(*current),
                retry_after_ms: None,
            }
        }
        UserGovernanceAdmissionError::PolicyStale { .. }
        | UserGovernanceAdmissionError::Internal(_) => {
            return DiagnosticDetailV5::GovernanceFailed(GovernanceFailedDetailV1 {
                failure: GovernanceFailureKindV1::RuntimeStateUnavailable,
            });
        }
    };
    DiagnosticDetailV5::GovernanceRejected(rejected)
}

fn user_governance_error_to_proxy_error(
    api_key: &CacheApiKey,
    error: UserGovernanceAdmissionError,
) -> ProxyError {
    match error {
        UserGovernanceAdmissionError::Disabled => governance_error(
            ProxyErrorCode::ApiKeyDisabledError,
            "API key owner is disabled",
        ),
        UserGovernanceAdmissionError::PolicyStale {
            expected_revision,
            cached_revision,
        } => internal_error(
            ExecutionStage::Governance,
            format!(
                "User policy revision {expected_revision} is unpublished (cached {cached_revision:?})"
            ),
        ),
        UserGovernanceAdmissionError::RateLimited {
            limit,
            current,
            retry_after,
        } => governance_error_with_retry_after(
            ProxyErrorCode::RateLimitError,
            format!(
                "User owning API key '{}' exceeded rate_limit_rpm={limit} (current_window_requests={current})",
                api_key.name
            ),
            retry_after,
        ),
        UserGovernanceAdmissionError::ConcurrencyLimited { limit, current } => governance_error(
            ProxyErrorCode::ConcurrencyLimitError,
            format!(
                "User owning API key '{}' exceeded max_concurrent_requests={limit} (current={current})",
                api_key.name
            ),
        ),
        UserGovernanceAdmissionError::Internal(message) => internal_error(
            ExecutionStage::Governance,
            format!("User governance state unavailable: {message}"),
        ),
    }
}

fn duration_millis_saturated(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn governance_diagnostic_detail(error: &ApiKeyGovernanceAdmissionError) -> DiagnosticDetailV5 {
    let rejected = match error {
        ApiKeyGovernanceAdmissionError::Internal(_) => {
            return DiagnosticDetailV5::GovernanceFailed(GovernanceFailedDetailV1 {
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
    DiagnosticDetailV5::GovernanceRejected(rejected)
}

fn record_governance_diagnostic(evidence: &RequestEvidenceHandle, detail: DiagnosticDetailV5) {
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

fn invalid_credential(position: &'static str) -> ProxyError {
    authentication_error(
        ProxyErrorCode::InvalidRequestError,
        format!("Invalid API key format at {position}."),
    )
}

fn valid_key(value: &str) -> bool {
    !value.is_empty()
        && !value.chars().any(|character| {
            character.is_control() || character.is_whitespace() || character == ','
        })
}

fn extract_proxy_api_key(
    protocol: DownstreamProtocol,
    headers: &HeaderMap,
    params: &ProxyQuery,
) -> Result<(String, ApiKeyPosition), ProxyError> {
    let mut candidates = Vec::new();
    for header in headers.get_all(AUTHORIZATION) {
        let value = header
            .to_str()
            .map_err(|_| invalid_credential("Authorization header"))?;
        let mut parts = value.split_whitespace();
        let scheme = parts.next();
        let token = parts.next();
        if !scheme.is_some_and(|part| part.eq_ignore_ascii_case("Bearer"))
            || token.is_none_or(|part| !valid_key(part))
            || parts.next().is_some()
        {
            return Err(invalid_credential("Authorization header"));
        }
        candidates.push((
            token.unwrap().to_owned(),
            ApiKeyPosition::AuthorizationHeader,
        ));
    }

    let native_header = match protocol {
        DownstreamProtocol::Anthropic => Some(("x-api-key", ApiKeyPosition::XApiKeyHeader)),
        DownstreamProtocol::Gemini => Some(("x-goog-api-key", ApiKeyPosition::XGoogApiKeyHeader)),
        DownstreamProtocol::Openai | DownstreamProtocol::Responses => None,
    };
    if let Some((name, position)) = native_header {
        for header in headers.get_all(name) {
            let value = header.to_str().map_err(|_| invalid_credential(name))?;
            if !valid_key(value) {
                return Err(invalid_credential(name));
            }
            candidates.push((value.to_owned(), position));
        }
    }

    if protocol != DownstreamProtocol::Anthropic {
        for value in params.values("key") {
            if !valid_key(value) {
                return Err(invalid_credential("key query parameter"));
            }
            candidates.push((value.to_owned(), ApiKeyPosition::KeyQuery));
        }
    }

    let Some((first, position)) = candidates.first() else {
        return Err(authentication_error(
            ProxyErrorCode::AuthenticationError,
            "Missing API key in a supported credential position.",
        ));
    };
    if candidates
        .iter()
        .any(|(candidate, _)| candidate.as_bytes() != first.as_bytes())
    {
        return Err(authentication_error(
            ProxyErrorCode::InvalidRequestError,
            "Conflicting API key values in supported credential positions.",
        ));
    }
    Ok((first.clone(), *position))
}

// Checks system API key from AppState cache
pub(crate) async fn check_system_api_key(
    app_state: &AppState,
    key_str: &str,
    position: ApiKeyPosition,
) -> Result<ApiKeyCheckResult, ProxyError> {
    match app_state.catalog().get_api_key(key_str).await {
        Ok(Some(api_key)) => {
            let user_identity = resolve_user_identity(app_state, &api_key).await?;
            Ok(ApiKeyCheckResult {
                api_key,
                position,
                user_identity,
            })
        }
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
}

pub(crate) async fn resolve_user_identity(
    app_state: &AppState,
    api_key: &CacheApiKey,
) -> Result<Option<UserIdentity>, ProxyError> {
    let key =
        match UserKeyRepository::get_by_hash(app_state.database(), &api_key.api_key_hash).await {
            Ok(key) => key,
            Err(error) => {
                // Source-Schema fixtures still exercise historical V19 behavior.
                // The production binary has no branch that accepts a missing User table.
                #[cfg(test)]
                if error.to_string().contains("no such table: users")
                    || error
                        .to_string()
                        .contains("relation \"users\" does not exist")
                {
                    return Ok(None);
                }
                return Err(internal_error(
                    ExecutionStage::Authentication,
                    format!("failed to resolve authenticated User: {error}"),
                ));
            }
        };
    let key = key.filter(|key| key.id == api_key.id).ok_or_else(|| {
        authentication_error(
            ProxyErrorCode::AuthenticationError,
            "API key credential is no longer active",
        )
    })?;
    if !key.user_enabled || !key.is_enabled {
        return Err(authentication_error(
            ProxyErrorCode::ApiKeyDisabledError,
            "API key or its owner is disabled",
        ));
    }
    if key
        .expires_at
        .is_some_and(|expires_at| expires_at <= chrono::Utc::now().timestamp_millis())
    {
        return Err(authentication_error(
            ProxyErrorCode::ApiKeyExpiredError,
            "API key has expired",
        ));
    }
    let identity = UserIdentity::try_new(key.user_id, key.username).map_err(|error| {
        internal_error(
            ExecutionStage::Authentication,
            format!("invalid User identity: {error}"),
        )
    })?;
    Ok(Some(identity))
}

async fn classify_missing_active_api_key(
    app_state: &AppState,
    key_str: &str,
) -> Result<ApiKeyCheckResult, ProxyError> {
    let state = ApiKeyRepository::get_by_hash(app_state.database(), &hash_api_key(key_str))
        .await
        .map(|key| {
            key.map_or(ApiKeyAuthenticationState::InvalidOrDeleted, |key| {
                classify_api_key_authentication(&key, chrono::Utc::now().timestamp_millis())
            })
        })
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
