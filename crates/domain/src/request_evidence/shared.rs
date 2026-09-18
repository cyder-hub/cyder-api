//! Source-free immutable request facts, shared by current and frozen evidence.

use super::normalization::normalize_error_summary;
use crate::enums::{
    ActualResponseMode, ExecutionStage, ModelKind, ProxyErrorCode, RequestRecordStatus,
    ResponseVisibility, TimeoutPhase,
};
use http::Method;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NormalizedText {
    value: String,
    truncated: bool,
    original_bytes: usize,
}

impl NormalizedText {
    pub(super) fn new(value: String, truncated: bool, original_bytes: usize) -> Self {
        Self {
            value,
            truncated,
            original_bytes,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub const fn truncated(&self) -> bool {
        self.truncated
    }

    pub const fn original_bytes(&self) -> usize {
        self.original_bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UrlSnapshot(NormalizedText);

impl UrlSnapshot {
    pub(super) fn from_normalized(value: NormalizedText) -> Self {
        Self(value)
    }

    pub fn value(&self) -> &str {
        self.0.value()
    }

    pub const fn truncated(&self) -> bool {
        self.0.truncated()
    }

    pub const fn original_bytes(&self) -> usize {
        self.0.original_bytes()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestRecordId(String);

impl RequestRecordId {
    pub fn parse(value: impl Into<String>) -> Result<Self, RequestRecordValidationError> {
        let value = value.into();
        let parsed = Uuid::parse_str(&value)
            .map_err(|_| invalid("request_id", "must be a canonical UUID"))?;
        if parsed.hyphenated().to_string() != value {
            return Err(invalid(
                "request_id",
                "must use lowercase hyphenated canonical UUID form",
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiKeySnapshot {
    pub id: i64,
    pub version_id: i64,
    pub credential_id: i64,
    pub name: String,
    pub key_prefix: String,
    pub key_last4: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub provider_key: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub name: String,
    pub real_model_name: String,
    pub model_kind: ModelKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogicalModelSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub name: String,
    pub revision: i64,
}

impl LogicalModelSnapshot {
    pub fn try_new(
        id: i64,
        version_id: i64,
        name: String,
        revision: i64,
    ) -> Result<Self, RequestRecordValidationError> {
        let snapshot = Self {
            id,
            version_id,
            name,
            revision,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub fn validate(&self) -> Result<(), RequestRecordValidationError> {
        validate_positive("logical_model.id", self.id)?;
        validate_positive("logical_model.version_id", self.version_id)?;
        crate::logical_model::validate_logical_model_name(&self.name).map_err(|_| {
            invalid(
                "logical_model.name",
                "must be a valid canonical Logical Model name",
            )
        })?;
        if self.revision < 0 {
            return Err(invalid("logical_model.revision", "must be non-negative"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpstreamSnapshot {
    pub method: Option<String>,
    pub request_url: Option<UrlSnapshot>,
    pub http_status: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestedModelNamespace {
    Physical,
    Logical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestedModelVariant {
    Base,
    Suffix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestTimingInput {
    pub received_at: i64,
    pub total_duration_ms: i64,
    pub upstream_request_sent_at: Option<i64>,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub upstream_response_headers_after_ms: Option<i64>,
    pub upstream_first_body_chunk_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub max_upstream_response_idle_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestTiming {
    pub received_at: i64,
    pub completed_at: i64,
    pub total_duration_ms: i64,
    pub upstream_request_sent_at: Option<i64>,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub upstream_response_headers_after_ms: Option<i64>,
    pub upstream_first_body_chunk_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub max_upstream_response_idle_ms: Option<i64>,
    #[serde(skip)]
    _sealed: (),
}

impl RequestTiming {
    pub fn try_new(input: RequestTimingInput) -> Result<Self, RequestRecordValidationError> {
        if input.received_at < 0 {
            return Err(invalid("timing.received_at", "must be non-negative"));
        }
        if input.total_duration_ms < 0 {
            return Err(invalid("timing.total_duration_ms", "must be non-negative"));
        }
        if input
            .upstream_request_sent_at
            .is_some_and(|value| value < 0)
        {
            return Err(invalid(
                "timing.upstream_request_sent_at",
                "must be non-negative",
            ));
        }
        if input.upstream_request_sent_at.is_some()
            != input.upstream_request_sent_after_ms.is_some()
        {
            return Err(invalid(
                "timing.upstream_request_sent_at",
                "must be present exactly when upstream_request_sent_after_ms is present",
            ));
        }

        for (field, value) in [
            (
                "timing.upstream_request_sent_after_ms",
                input.upstream_request_sent_after_ms,
            ),
            (
                "timing.upstream_response_headers_after_ms",
                input.upstream_response_headers_after_ms,
            ),
            (
                "timing.upstream_first_body_chunk_after_ms",
                input.upstream_first_body_chunk_after_ms,
            ),
            (
                "timing.first_response_body_after_ms",
                input.first_response_body_after_ms,
            ),
            ("timing.first_token_after_ms", input.first_token_after_ms),
            (
                "timing.max_upstream_response_idle_ms",
                input.max_upstream_response_idle_ms,
            ),
        ] {
            if let Some(value) = value
                && !(0..=input.total_duration_ms).contains(&value)
            {
                return Err(invalid(field, "must be between zero and total_duration_ms"));
            }
        }

        validate_order(
            "timing.upstream_request_sent_after_ms",
            input.upstream_request_sent_after_ms,
            "timing.upstream_response_headers_after_ms",
            input.upstream_response_headers_after_ms,
        )?;
        validate_order(
            "timing.upstream_response_headers_after_ms",
            input.upstream_response_headers_after_ms,
            "timing.upstream_first_body_chunk_after_ms",
            input.upstream_first_body_chunk_after_ms,
        )?;
        validate_order(
            "timing.upstream_request_sent_after_ms",
            input.upstream_request_sent_after_ms,
            "timing.first_response_body_after_ms",
            input.first_response_body_after_ms,
        )?;
        validate_order(
            "timing.first_response_body_after_ms",
            input.first_response_body_after_ms,
            "timing.first_token_after_ms",
            input.first_token_after_ms,
        )?;

        let completed_at = input
            .received_at
            .checked_add(input.total_duration_ms)
            .ok_or_else(|| invalid("timing.completed_at", "timestamp overflow"))?;

        Ok(Self {
            received_at: input.received_at,
            completed_at,
            total_duration_ms: input.total_duration_ms,
            upstream_request_sent_at: input.upstream_request_sent_at,
            upstream_request_sent_after_ms: input.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: input.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: input.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: input.first_response_body_after_ms,
            first_token_after_ms: input.first_token_after_ms,
            max_upstream_response_idle_ms: input.max_upstream_response_idle_ms,
            _sealed: (),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorFacts {
    pub code: ProxyErrorCode,
    pub http_status: u16,
    pub timeout_phase: Option<TimeoutPhase>,
    pub retry_after_seconds: Option<u64>,
    summary: NormalizedText,
    #[serde(skip)]
    _sealed: (),
}

impl ErrorFacts {
    pub(crate) fn normalized_summary(&self) -> &NormalizedText {
        &self.summary
    }

    pub fn summary(&self) -> &str {
        self.summary.value()
    }

    pub const fn summary_truncated(&self) -> bool {
        self.summary.truncated()
    }

    pub const fn summary_original_bytes(&self) -> usize {
        self.summary.original_bytes()
    }

    pub fn try_new(
        code: ProxyErrorCode,
        http_status: u16,
        timeout_phase: Option<TimeoutPhase>,
        retry_after_seconds: Option<u64>,
        public_summary: &str,
    ) -> Result<Self, RequestRecordValidationError> {
        if !(400..=599).contains(&http_status) {
            return Err(invalid(
                "outcome.error_http_status",
                "must be a 4xx or 5xx status",
            ));
        }
        if retry_after_seconds == Some(0) {
            return Err(invalid(
                "outcome.retry_after_seconds",
                "must be positive when present",
            ));
        }
        let summary = normalize_error_summary(public_summary);
        if summary.value().is_empty() {
            return Err(invalid(
                "outcome.error_summary",
                "must not be empty after normalization",
            ));
        }
        Ok(Self {
            code,
            http_status,
            timeout_phase,
            retry_after_seconds,
            summary,
            _sealed: (),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalOutcome {
    pub status: RequestRecordStatus,
    pub stage: ExecutionStage,
    pub visibility: ResponseVisibility,
    pub error: Option<ErrorFacts>,
    #[serde(skip)]
    _sealed: (),
}

impl TerminalOutcome {
    pub fn success(visibility: ResponseVisibility) -> Self {
        Self {
            status: RequestRecordStatus::Success,
            stage: ExecutionStage::DownstreamSend,
            visibility,
            error: None,
            _sealed: (),
        }
    }

    pub fn error(
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> Result<Self, RequestRecordValidationError> {
        if error.code.is_cancellation() {
            return Err(invalid(
                "outcome.error_code",
                "cancellation error codes require CANCELLED status",
            ));
        }
        Ok(Self {
            status: RequestRecordStatus::Error,
            stage,
            visibility,
            error: Some(error),
            _sealed: (),
        })
    }

    pub fn cancelled(
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> Result<Self, RequestRecordValidationError> {
        if !error.code.is_cancellation() {
            return Err(invalid(
                "outcome.error_code",
                "CANCELLED status requires a cancellation error code",
            ));
        }
        Ok(Self {
            status: RequestRecordStatus::Cancelled,
            stage,
            visibility,
            error: Some(error),
            _sealed: (),
        })
    }
}

pub(crate) fn validate_logical_model(
    logical_model: Option<&LogicalModelSnapshot>,
) -> Result<(), RequestRecordValidationError> {
    let Some(logical_model) = logical_model else {
        return Ok(());
    };
    logical_model.validate()
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid request record field `{field}`: {reason}")]
pub struct RequestRecordValidationError {
    pub field: &'static str,
    pub reason: &'static str,
}

pub(crate) fn invalid(field: &'static str, reason: &'static str) -> RequestRecordValidationError {
    RequestRecordValidationError { field, reason }
}

fn validate_order(
    earlier_field: &'static str,
    earlier: Option<i64>,
    later_field: &'static str,
    later: Option<i64>,
) -> Result<(), RequestRecordValidationError> {
    if let (Some(earlier), Some(later)) = (earlier, later)
        && earlier > later
    {
        return Err(invalid(
            later_field,
            match earlier_field {
                "timing.upstream_request_sent_after_ms" => {
                    "must not precede upstream_request_sent_after_ms"
                }
                "timing.upstream_response_headers_after_ms" => {
                    "must not precede upstream_response_headers_after_ms"
                }
                "timing.first_response_body_after_ms" => {
                    "must not precede first_response_body_after_ms"
                }
                _ => "violates timing order",
            },
        ));
    }
    Ok(())
}

pub fn validate_actual_response(
    mode: ActualResponseMode,
    http_status: Option<u16>,
) -> Result<(), RequestRecordValidationError> {
    match (mode, http_status) {
        (ActualResponseMode::NotFormed, None) => Ok(()),
        (ActualResponseMode::NonStreaming | ActualResponseMode::Streaming, Some(100..=599)) => {
            Ok(())
        }
        (ActualResponseMode::NotFormed, Some(_)) => Err(invalid(
            "outcome.downstream_http_status",
            "must be null when actual_response_mode is NOT_FORMED",
        )),
        (ActualResponseMode::NonStreaming | ActualResponseMode::Streaming, None) => Err(invalid(
            "outcome.downstream_http_status",
            "must be present when an actual response was formed",
        )),
        (_, Some(_)) => Err(invalid(
            "outcome.downstream_http_status",
            "must be a valid HTTP status",
        )),
    }
}

pub(crate) fn normalize_method(
    field: &'static str,
    value: &str,
) -> Result<String, RequestRecordValidationError> {
    Method::from_bytes(value.as_bytes())
        .map(|method| method.as_str().to_string())
        .map_err(|_| invalid(field, "must be a valid HTTP method"))
}

pub(crate) fn validate_positive(
    field: &'static str,
    value: i64,
) -> Result<(), RequestRecordValidationError> {
    if value <= 0 {
        return Err(invalid(field, "must be positive"));
    }
    Ok(())
}

pub(crate) fn validate_non_empty(
    field: &'static str,
    value: &str,
) -> Result<(), RequestRecordValidationError> {
    if value.is_empty() {
        return Err(invalid(field, "must not be empty"));
    }
    Ok(())
}

pub(crate) fn validate_optional_non_empty(
    field: &'static str,
    value: Option<&str>,
) -> Result<(), RequestRecordValidationError> {
    if value == Some("") {
        return Err(invalid(field, "must be null rather than empty"));
    }
    Ok(())
}

pub(crate) fn has_upstream_timing(timing: &RequestTiming) -> bool {
    timing.upstream_request_sent_after_ms.is_some()
        || timing.upstream_response_headers_after_ms.is_some()
        || timing.upstream_first_body_chunk_after_ms.is_some()
        || timing.first_response_body_after_ms.is_some()
        || timing.first_token_after_ms.is_some()
        || timing.max_upstream_response_idle_ms.is_some()
}
