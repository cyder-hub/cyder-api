//! Closed projections for retained request failures and current console reads.
//! Neither contract accepts provider text, route details, or operator notes.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SelfErrorCategory {
    Credential,
    Access,
    Limit,
    Balance,
    Request,
    UpstreamTimeout,
    UpstreamLimit,
    Upstream,
    Gateway,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SelfErrorAction {
    CheckKeys,
    ViewModels,
    ViewCredit,
    CheckRequest,
    WaitAndRetry,
    ContactAdmin,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordError {
    pub category: SelfErrorCategory,
    pub description: &'static str,
    pub actions: &'static [SelfErrorAction],
}

pub(super) fn record_error(status: &str, code: Option<&str>) -> Option<SelfRecordError> {
    use SelfErrorCategory::*;
    let category = match status {
        "SUCCESS" => return None,
        "CANCELLED" => Cancelled,
        "ERROR" => match code.unwrap_or("") {
            "authentication_error" | "api_key_disabled_error" | "api_key_expired_error" => {
                Credential
            }
            "permission_error" => Access,
            "rate_limit_error" | "concurrency_limit_error" | "quota_exhausted_error" => Limit,
            "credit_balance_exhausted" => Balance,
            "invalid_request_error"
            | "request_body_too_large_error"
            | "unsupported_capability_error"
            | "request_patch_conflict_error" => Request,
            "upstream_timeout_error" => UpstreamTimeout,
            "upstream_rate_limit_error" => UpstreamLimit,
            "upstream_invalid_request_error"
            | "upstream_authentication_error"
            | "upstream_payload_too_large_error"
            | "upstream_service_error"
            | "upstream_unexpected_status_error"
            | "upstream_connect_error"
            | "upstream_request_error"
            | "upstream_response_error" => Upstream,
            _ => Gateway,
        },
        _ => Gateway,
    };
    use SelfErrorAction::*;
    let (description, actions): (_, &'static [SelfErrorAction]) = match category {
        Credential => (
            "The request credential was unavailable.",
            &[CheckKeys, ContactAdmin],
        ),
        Access => (
            "The request was not permitted.",
            &[ViewModels, ContactAdmin],
        ),
        Limit => (
            "A request limit was reached.",
            &[WaitAndRetry, ContactAdmin],
        ),
        Balance => (
            "Available credit was insufficient.",
            &[ViewCredit, ContactAdmin],
        ),
        Request => (
            "The request could not be accepted.",
            &[CheckRequest, ViewModels, ContactAdmin],
        ),
        UpstreamTimeout => (
            "The upstream service timed out.",
            &[WaitAndRetry, ContactAdmin],
        ),
        UpstreamLimit => (
            "The upstream service limited the request.",
            &[WaitAndRetry, ContactAdmin],
        ),
        Upstream => (
            "The upstream service could not complete the request.",
            &[ContactAdmin],
        ),
        Gateway => (
            "The gateway could not complete the request.",
            &[ContactAdmin],
        ),
        Cancelled => ("The request was cancelled.", &[CheckRequest, ContactAdmin]),
    };
    Some(SelfRecordError {
        category,
        description,
        actions,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SelfQueryReason {
    Credential,
    Access,
    Invalid,
    NotFound,
    Busy,
    Timeout,
    Unavailable,
}

#[derive(Serialize)]
pub(crate) struct SelfQueryError {
    pub reason: SelfQueryReason,
    pub actions: &'static [SelfErrorAction],
}

impl SelfQueryError {
    pub(crate) fn from_code(code: usize) -> Self {
        use SelfErrorAction::*;
        use SelfQueryReason::*;
        let (reason, actions): (_, &'static [SelfErrorAction]) = match code {
            1410 => (Credential, &[ContactAdmin]),
            1411 => (Access, &[ContactAdmin]),
            1400 | 1412 => (Invalid, &[ContactAdmin]),
            1424 => (NotFound, &[ContactAdmin]),
            1413 | 1426 => (Busy, &[WaitAndRetry, ContactAdmin]),
            1427 => (Timeout, &[WaitAndRetry, ContactAdmin]),
            _ => (Unavailable, &[ContactAdmin]),
        };
        Self { reason, actions }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn all_ten_categories_have_closed_actions_and_safe_descriptions() {
        for (status, code, category, actions) in [
            (
                "ERROR",
                "api_key_expired_error",
                "CREDENTIAL",
                json!(["CHECK_KEYS", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "permission_error",
                "ACCESS",
                json!(["VIEW_MODELS", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "concurrency_limit_error",
                "LIMIT",
                json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "credit_balance_exhausted",
                "BALANCE",
                json!(["VIEW_CREDIT", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "invalid_request_error",
                "REQUEST",
                json!(["CHECK_REQUEST", "VIEW_MODELS", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "upstream_timeout_error",
                "UPSTREAM_TIMEOUT",
                json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "upstream_rate_limit_error",
                "UPSTREAM_LIMIT",
                json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"]),
            ),
            (
                "ERROR",
                "upstream_response_error",
                "UPSTREAM",
                json!(["CONTACT_ADMIN"]),
            ),
            ("ERROR", "server_error", "GATEWAY", json!(["CONTACT_ADMIN"])),
            (
                "CANCELLED",
                "SECRET_PROVIDER_TEXT",
                "CANCELLED",
                json!(["CHECK_REQUEST", "CONTACT_ADMIN"]),
            ),
        ] {
            let value = serde_json::to_value(record_error(status, Some(code)).unwrap()).unwrap();
            assert_eq!(value["category"], category);
            assert_eq!(value["actions"], actions);
            assert_eq!(value.as_object().unwrap().len(), 3);
            assert!(!value.to_string().contains("SECRET_PROVIDER_TEXT"));
            assert!(value["description"].is_string());
        }
    }

    #[test]
    fn unknown_text_and_status_never_infer_upstream_or_echo_private_details() {
        for code in [
            None,
            Some("upstream_SECRET_PRIVATE_URL_ADMIN_NOTE"),
            Some("upstream_future_error"),
            Some("permission_error SECRET"),
        ] {
            let value = record_error("ERROR", code).unwrap();
            assert_eq!(value.category, SelfErrorCategory::Gateway);
            assert!(!serde_json::to_string(&value).unwrap().contains("SECRET"));
        }
        assert_eq!(
            record_error("UNKNOWN_SECRET_STATUS", Some("permission_error"))
                .unwrap()
                .category,
            SelfErrorCategory::Gateway
        );
        assert!(record_error("SUCCESS", Some("upstream_response_error")).is_none());
    }

    #[test]
    fn every_current_upstream_code_is_explicitly_classified() {
        for code in cyder_domain::enums::ProxyErrorCode::ALL {
            if code.as_str().starts_with("upstream_") {
                assert!(
                    matches!(
                        record_error("ERROR", Some(code.as_str())).unwrap().category,
                        SelfErrorCategory::Upstream
                            | SelfErrorCategory::UpstreamTimeout
                            | SelfErrorCategory::UpstreamLimit
                    ),
                    "{}",
                    code.as_str()
                );
            }
        }
    }

    #[test]
    fn personal_and_operations_keep_limit_timeout_and_cancellation_semantics() {
        use cyder_domain::{
            enums::{ProxyErrorCode, RequestRecordStatus, UpstreamOutcome},
            statistics::quality::{
                QualityFailureCategory, QualityFailureEvidence, classify_quality_failure,
            },
        };
        for (status, code, dispatched, http, personal, operations) in [
            (
                RequestRecordStatus::Error,
                ProxyErrorCode::RateLimitError,
                false,
                None,
                SelfErrorCategory::Limit,
                QualityFailureCategory::UserRateLimit,
            ),
            (
                RequestRecordStatus::Error,
                ProxyErrorCode::ConcurrencyLimitError,
                false,
                None,
                SelfErrorCategory::Limit,
                QualityFailureCategory::UserConcurrency,
            ),
            (
                RequestRecordStatus::Error,
                ProxyErrorCode::QuotaExhaustedError,
                false,
                None,
                SelfErrorCategory::Limit,
                QualityFailureCategory::UserQuota,
            ),
            (
                RequestRecordStatus::Error,
                ProxyErrorCode::UpstreamRateLimitError,
                true,
                Some(429),
                SelfErrorCategory::UpstreamLimit,
                QualityFailureCategory::UpstreamRateLimit,
            ),
            (
                RequestRecordStatus::Error,
                ProxyErrorCode::UpstreamTimeoutError,
                true,
                None,
                SelfErrorCategory::UpstreamTimeout,
                QualityFailureCategory::UpstreamTimeout,
            ),
            (
                RequestRecordStatus::Cancelled,
                ProxyErrorCode::ClientCancelledError,
                true,
                None,
                SelfErrorCategory::Cancelled,
                QualityFailureCategory::Cancelled,
            ),
            (
                RequestRecordStatus::Cancelled,
                ProxyErrorCode::GatewayShutdownError,
                true,
                None,
                SelfErrorCategory::Cancelled,
                QualityFailureCategory::Cancelled,
            ),
        ] {
            let safe = record_error(status.as_str(), Some(code.as_str())).unwrap();
            let classified = classify_quality_failure(QualityFailureEvidence {
                status,
                code: Some(code),
                dispatched: Some(dispatched),
                upstream_outcome: Some(if dispatched {
                    UpstreamOutcome::Failed
                } else {
                    UpstreamOutcome::NotDispatched
                }),
                upstream_http_status: http,
                user_known: true,
                primary_model_known: dispatched,
            })
            .unwrap();
            assert_eq!(safe.category, personal);
            assert_eq!(classified.category, operations);
            assert_eq!(
                classified.upstream_429_proven,
                code == ProxyErrorCode::UpstreamRateLimitError
            );
            assert_eq!(
                serde_json::to_value(safe)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .len(),
                3
            );
        }
    }

    #[test]
    fn current_console_reasons_do_not_treat_browser_sessions_as_proxy_keys() {
        for (code, reason) in [
            (1400, "INVALID"),
            (1410, "CREDENTIAL"),
            (1411, "ACCESS"),
            (1413, "BUSY"),
            (1424, "NOT_FOUND"),
            (1425, "UNAVAILABLE"),
            (1426, "BUSY"),
            (1427, "TIMEOUT"),
            (9999, "UNAVAILABLE"),
        ] {
            let value = serde_json::to_value(SelfQueryError::from_code(code)).unwrap();
            assert_eq!(value["reason"], reason);
            assert_eq!(value.as_object().unwrap().len(), 2);
            assert!(!value.to_string().contains("CHECK_KEYS"));
            assert!(value.get("request_id").is_none());
            assert!(value.get("description").is_none());
            assert_ne!(value["actions"], Value::Null);
        }
    }
}
