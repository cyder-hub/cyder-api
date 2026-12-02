use serde::{Deserialize, Serialize};

use crate::enums::{ProxyErrorCode, RequestRecordStatus, UpstreamOutcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualityFailureCategory {
    Identity,
    Authorization,
    UserRateLimit,
    UserConcurrency,
    UserQuota,
    Balance,
    Request,
    Configuration,
    Transform,
    Network,
    UpstreamAuthentication,
    UpstreamRateLimit,
    UpstreamTimeout,
    UpstreamIncompleteResponse,
    UpstreamService,
    UpstreamRequest,
    UpstreamUnexpectedStatus,
    Cancelled,
    Persistence,
    Capacity,
    DownstreamSend,
    SensitiveContent,
    Gateway,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualityFailureScope {
    Global,
    User,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualityFailureEvidence {
    pub status: RequestRecordStatus,
    pub code: Option<ProxyErrorCode>,
    pub dispatched: Option<bool>,
    pub upstream_outcome: Option<UpstreamOutcome>,
    /// Actual upstream response status, never the downstream status.
    pub upstream_http_status: Option<u16>,
    pub user_known: bool,
    pub primary_model_known: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualityFailureClassification {
    pub category: QualityFailureCategory,
    pub scope: QualityFailureScope,
    pub dispatched: Option<bool>,
    pub upstream_429_proven: bool,
    pub upstream_availability_failure: bool,
}

/// Historical adapters accept only an exact member of the current closed code
/// vocabulary. Unrecognized legacy text stays unknown and is never echoed.
pub fn retained_proxy_error_code(value: &str) -> Option<ProxyErrorCode> {
    ProxyErrorCode::ALL
        .into_iter()
        .find(|code| code.as_str() == value)
}

pub fn classify_quality_failure(
    evidence: QualityFailureEvidence,
) -> Option<QualityFailureClassification> {
    use ProxyErrorCode as Code;
    use QualityFailureCategory as Category;
    if evidence.status == RequestRecordStatus::Success {
        return None;
    }
    let upstream_failed = evidence.dispatched == Some(true)
        && matches!(
            evidence.upstream_outcome,
            Some(UpstreamOutcome::Failed | UpstreamOutcome::Indeterminate)
        );
    let http_category = || match evidence.upstream_http_status {
        Some(401 | 403) => Category::UpstreamAuthentication,
        Some(429) => Category::UpstreamRateLimit,
        Some(408 | 504) => Category::UpstreamTimeout,
        Some(500..=599) => Category::UpstreamService,
        Some(400..=499) => Category::UpstreamRequest,
        Some(100..=399) => Category::UpstreamUnexpectedStatus,
        _ => Category::Unknown,
    };
    let category = if evidence.status == RequestRecordStatus::Cancelled {
        Category::Cancelled
    } else {
        match evidence.code {
            Some(
                Code::AuthenticationError | Code::ApiKeyDisabledError | Code::ApiKeyExpiredError,
            ) => Category::Identity,
            Some(Code::PermissionError) => Category::Authorization,
            Some(Code::RateLimitError) => Category::UserRateLimit,
            Some(Code::ConcurrencyLimitError) => Category::UserConcurrency,
            Some(Code::QuotaExhaustedError) => Category::UserQuota,
            Some(Code::CreditBalanceExhausted) => Category::Balance,
            Some(
                Code::InvalidRequestError
                | Code::RequestBodyTooLargeError
                | Code::UnsupportedCapabilityError
                | Code::RequestPatchConflictError,
            ) => Category::Request,
            Some(Code::ConfigurationRestartRequiredError | Code::ProviderConfigurationError) => {
                Category::Configuration
            }
            Some(Code::ProtocolTransformError) => Category::Transform,
            Some(Code::BillingServiceUnavailable | Code::ServerError) => Category::Gateway,
            Some(Code::ClientCancelledError | Code::GatewayShutdownError) => Category::Unknown,
            Some(Code::DownstreamSendError) => Category::DownstreamSend,
            Some(Code::ImageCapacityUnavailable) => Category::Capacity,
            Some(
                Code::SensitiveContentBlocked
                | Code::SensitiveContentRuleConflict
                | Code::SensitiveContentReplacementCollision
                | Code::SensitiveContentLimitExceeded
                | Code::SensitiveContentPolicyUnavailable
                | Code::SensitiveContentBusy
                | Code::SensitiveContentProcessingFailed,
            ) => Category::SensitiveContent,
            // A typed upstream code without retained dispatch/outcome proof is
            // not a proven upstream sample, particularly for legacy records.
            Some(
                Code::UpstreamInvalidRequestError
                | Code::UpstreamAuthenticationError
                | Code::UpstreamRateLimitError
                | Code::UpstreamPayloadTooLargeError
                | Code::UpstreamTimeoutError
                | Code::UpstreamServiceError
                | Code::UpstreamUnexpectedStatusError
                | Code::UpstreamConnectError
                | Code::UpstreamRequestError
                | Code::UpstreamResponseError,
            ) if !upstream_failed => Category::Unknown,
            Some(Code::UpstreamAuthenticationError) => {
                if matches!(evidence.upstream_http_status, None | Some(401 | 403)) {
                    Category::UpstreamAuthentication
                } else {
                    Category::Unknown
                }
            }
            Some(Code::UpstreamRateLimitError) => {
                if matches!(evidence.upstream_http_status, None | Some(429)) {
                    Category::UpstreamRateLimit
                } else {
                    Category::Unknown
                }
            }
            Some(Code::UpstreamTimeoutError) => Category::UpstreamTimeout,
            Some(Code::UpstreamConnectError | Code::UpstreamRequestError) => Category::Network,
            Some(Code::UpstreamResponseError) => Category::UpstreamIncompleteResponse,
            Some(Code::UpstreamInvalidRequestError | Code::UpstreamPayloadTooLargeError) => {
                Category::UpstreamRequest
            }
            Some(Code::UpstreamServiceError) => {
                if matches!(evidence.upstream_http_status, None | Some(500..=599)) {
                    Category::UpstreamService
                } else {
                    Category::Unknown
                }
            }
            Some(Code::UpstreamUnexpectedStatusError) => http_category(),
            None => {
                if upstream_failed {
                    http_category()
                } else {
                    Category::Unknown
                }
            }
        }
    };
    let scope = if evidence.primary_model_known
        && evidence.dispatched == Some(true)
        && matches!(
            evidence.upstream_outcome,
            Some(
                UpstreamOutcome::Succeeded
                    | UpstreamOutcome::Failed
                    | UpstreamOutcome::Indeterminate
            )
        ) {
        QualityFailureScope::Model
    } else if evidence.user_known {
        QualityFailureScope::User
    } else {
        QualityFailureScope::Global
    };
    Some(QualityFailureClassification {
        category,
        scope,
        dispatched: evidence.dispatched,
        upstream_429_proven: upstream_failed
            && category == Category::UpstreamRateLimit
            && evidence.upstream_http_status == Some(429),
        upstream_availability_failure: upstream_failed
            && matches!(
                category,
                Category::Network
                    | Category::UpstreamTimeout
                    | Category::UpstreamIncompleteResponse
                    | Category::UpstreamService
            ),
    })
}

/// An actual storage-owner gap is a global system observation. It cannot be
/// converted into a fabricated persisted request or guessed model identity.
pub fn classify_quality_persistence_failure() -> QualityFailureClassification {
    QualityFailureClassification {
        category: QualityFailureCategory::Persistence,
        scope: QualityFailureScope::Global,
        dispatched: None,
        upstream_429_proven: false,
        upstream_availability_failure: false,
    }
}
