use axum::http::Method;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    cost::CostSnapshot,
    schema::enum_def::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode,
        RequestOperation, RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    service::source_selector::SourceSelectionReason,
};

use super::normalization::normalize_error_summary;

#[derive(Debug, Clone, PartialEq, Eq)]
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

    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    pub(crate) const fn truncated(&self) -> bool {
        self.truncated
    }

    pub(crate) const fn original_bytes(&self) -> usize {
        self.original_bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UrlSnapshot(NormalizedText);

impl UrlSnapshot {
    pub(super) fn from_normalized(value: NormalizedText) -> Self {
        Self(value)
    }

    pub(crate) fn value(&self) -> &str {
        self.0.value()
    }

    pub(crate) const fn truncated(&self) -> bool {
        self.0.truncated()
    }

    pub(crate) const fn original_bytes(&self) -> usize {
        self.0.original_bytes()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct RequestRecordId(String);

impl RequestRecordId {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, RequestRecordValidationError> {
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

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApiKeySnapshot {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) key_prefix: String,
    pub(crate) key_last4: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderSnapshot {
    pub(crate) id: i64,
    pub(crate) provider_key: String,
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelSnapshot {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) real_model_name: String,
    pub(crate) model_kind: ModelKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderKeySnapshot {
    pub(crate) id: i64,
    pub(crate) key_prefix: String,
    pub(crate) key_last4: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceSnapshot {
    pub(crate) id: i64,
    pub(crate) profile_type: UpstreamProfileType,
    pub(crate) base_url: Option<UrlSnapshot>,
    pub(crate) upstream_protocol: UpstreamProtocol,
    pub(crate) selection_reason: SourceSelectionReason,
    pub(crate) provider_key: Option<ProviderKeySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetSnapshot {
    pub(crate) provider: ProviderSnapshot,
    pub(crate) model: ModelSnapshot,
    pub(crate) source: Option<SourceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpstreamSnapshot {
    pub(crate) method: Option<String>,
    pub(crate) request_url: Option<UrlSnapshot>,
    pub(crate) http_status: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageSummary {
    pub(crate) total_input_tokens: i64,
    pub(crate) total_output_tokens: i64,
    pub(crate) input_text_tokens: i64,
    pub(crate) output_text_tokens: i64,
    pub(crate) input_image_tokens: i64,
    pub(crate) output_image_tokens: i64,
    pub(crate) cache_read_tokens: i64,
    pub(crate) cache_write_tokens: i64,
    pub(crate) reasoning_tokens: i64,
    pub(crate) total_tokens: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CostSummary {
    pub(crate) estimated_cost_nanos: i64,
    pub(crate) estimated_cost_currency: String,
    pub(crate) cost_catalog_id: i64,
    pub(crate) cost_catalog_version_id: i64,
    pub(crate) snapshot: CostSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestTimingInput {
    pub(crate) received_at: i64,
    pub(crate) total_duration_ms: i64,
    pub(crate) upstream_request_sent_after_ms: Option<i64>,
    pub(crate) upstream_response_headers_after_ms: Option<i64>,
    pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
    pub(crate) first_response_body_after_ms: Option<i64>,
    pub(crate) first_token_after_ms: Option<i64>,
    pub(crate) max_upstream_response_idle_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestTiming {
    pub(crate) received_at: i64,
    pub(crate) completed_at: i64,
    pub(crate) total_duration_ms: i64,
    pub(crate) upstream_request_sent_after_ms: Option<i64>,
    pub(crate) upstream_response_headers_after_ms: Option<i64>,
    pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
    pub(crate) first_response_body_after_ms: Option<i64>,
    pub(crate) first_token_after_ms: Option<i64>,
    pub(crate) max_upstream_response_idle_ms: Option<i64>,
    _sealed: (),
}

impl RequestTiming {
    pub(crate) fn try_new(input: RequestTimingInput) -> Result<Self, RequestRecordValidationError> {
        if input.received_at < 0 {
            return Err(invalid("timing.received_at", "must be non-negative"));
        }
        if input.total_duration_ms < 0 {
            return Err(invalid("timing.total_duration_ms", "must be non-negative"));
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ErrorFacts {
    pub(crate) code: ProxyErrorCode,
    pub(crate) http_status: u16,
    pub(crate) timeout_phase: Option<TimeoutPhase>,
    pub(crate) retry_after_seconds: Option<u64>,
    pub(crate) summary: NormalizedText,
    _sealed: (),
}

impl ErrorFacts {
    pub(crate) fn try_new(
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalOutcome {
    pub(crate) status: RequestRecordStatus,
    pub(crate) stage: ExecutionStage,
    pub(crate) visibility: ResponseVisibility,
    pub(crate) error: Option<ErrorFacts>,
    _sealed: (),
}

impl TerminalOutcome {
    pub(crate) fn success(visibility: ResponseVisibility) -> Self {
        Self {
            status: RequestRecordStatus::Success,
            stage: ExecutionStage::DownstreamSend,
            visibility,
            error: None,
            _sealed: (),
        }
    }

    pub(crate) fn error(
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> Result<Self, RequestRecordValidationError> {
        if error.code == ProxyErrorCode::ClientCancelledError {
            return Err(invalid(
                "outcome.error_code",
                "client_cancelled_error requires CANCELLED status",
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

    pub(crate) fn cancelled(
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> Result<Self, RequestRecordValidationError> {
        if error.code != ProxyErrorCode::ClientCancelledError {
            return Err(invalid(
                "outcome.error_code",
                "CANCELLED status requires client_cancelled_error",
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestRecordInput {
    pub(crate) request_id: RequestRecordId,
    pub(crate) client_request_id: Option<String>,
    pub(crate) api_key: ApiKeySnapshot,
    pub(crate) client_ip: Option<String>,
    pub(crate) operation: RequestOperation,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) stream_mode: RequestStreamMode,
    pub(crate) downstream_method: String,
    pub(crate) downstream_request_url: Option<UrlSnapshot>,
    pub(crate) requested_model_name: Option<String>,
    pub(crate) base_requested_model_name: Option<String>,
    pub(crate) resolved_patch_suffix: Option<String>,
    pub(crate) target: Option<TargetSnapshot>,
    pub(crate) upstream: Option<UpstreamSnapshot>,
    pub(crate) actual_response_mode: ActualResponseMode,
    pub(crate) downstream_http_status: Option<u16>,
    pub(crate) outcome: TerminalOutcome,
    pub(crate) timing: RequestTiming,
    pub(crate) usage_summary: Option<UsageSummary>,
    pub(crate) cost_summary: Option<CostSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestRecord {
    pub(crate) request_id: RequestRecordId,
    pub(crate) client_request_id: Option<String>,
    pub(crate) api_key: ApiKeySnapshot,
    pub(crate) client_ip: Option<String>,
    pub(crate) operation: RequestOperation,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) stream_mode: RequestStreamMode,
    pub(crate) downstream_method: String,
    pub(crate) downstream_request_url: Option<UrlSnapshot>,
    pub(crate) requested_model_name: Option<String>,
    pub(crate) base_requested_model_name: Option<String>,
    pub(crate) resolved_patch_suffix: Option<String>,
    pub(crate) target: Option<TargetSnapshot>,
    pub(crate) upstream: Option<UpstreamSnapshot>,
    pub(crate) actual_response_mode: ActualResponseMode,
    pub(crate) downstream_http_status: Option<u16>,
    pub(crate) outcome: TerminalOutcome,
    pub(crate) timing: RequestTiming,
    pub(crate) usage_summary: Option<UsageSummary>,
    pub(crate) cost_summary: Option<CostSummary>,
    _sealed: (),
}

impl RequestRecord {
    pub(crate) fn try_new(
        mut input: RequestRecordInput,
    ) -> Result<Self, RequestRecordValidationError> {
        validate_positive("identity.api_key.id", input.api_key.id)?;
        validate_non_empty("identity.api_key.name", &input.api_key.name)?;
        validate_non_empty("identity.api_key.key_prefix", &input.api_key.key_prefix)?;
        validate_non_empty("identity.api_key.key_last4", &input.api_key.key_last4)?;

        input.downstream_method =
            normalize_method("request.downstream_method", &input.downstream_method)?;

        validate_optional_non_empty(
            "identity.client_request_id",
            input.client_request_id.as_deref(),
        )?;
        validate_optional_non_empty("identity.client_ip", input.client_ip.as_deref())?;
        validate_optional_non_empty(
            "request.requested_model_name",
            input.requested_model_name.as_deref(),
        )?;
        validate_optional_non_empty(
            "request.base_requested_model_name",
            input.base_requested_model_name.as_deref(),
        )?;
        validate_optional_non_empty(
            "request.resolved_patch_suffix",
            input.resolved_patch_suffix.as_deref(),
        )?;

        if input.operation != RequestOperation::Generation
            && input.stream_mode != RequestStreamMode::NonStreaming
        {
            return Err(invalid(
                "request.stream_mode",
                "non-generation operations must be NON_STREAMING",
            ));
        }
        if input.stream_mode == RequestStreamMode::Unknown
            && (input.operation != RequestOperation::Generation
                || input.outcome.status == RequestRecordStatus::Success
                || input.outcome.stage != ExecutionStage::Parse)
        {
            return Err(invalid(
                "request.stream_mode",
                "UNKNOWN is only valid for generation failures during body parsing",
            ));
        }

        validate_target(input.target.as_ref())?;
        validate_upstream(input.target.as_ref(), input.upstream.as_mut())?;
        validate_actual_response(input.actual_response_mode, input.downstream_http_status)?;
        validate_usage(input.usage_summary.as_ref())?;
        validate_cost(input.cost_summary.as_ref())?;

        if input.operation == RequestOperation::ModelsList {
            if input.target.is_some()
                || input.upstream.is_some()
                || has_upstream_timing(&input.timing)
                || input.usage_summary.is_some()
                || input.cost_summary.is_some()
            {
                return Err(invalid(
                    "request.operation",
                    "MODELS_LIST cannot contain target, upstream, usage, cost, or upstream timing facts",
                ));
            }
        }

        match input.outcome.status {
            RequestRecordStatus::Success => {
                if input.outcome.error.is_some()
                    || input.outcome.stage != ExecutionStage::DownstreamSend
                {
                    return Err(invalid(
                        "outcome.status",
                        "SUCCESS must terminate at downstream_send without error facts",
                    ));
                }
                match input.actual_response_mode {
                    ActualResponseMode::NonStreaming
                        if input.outcome.visibility != ResponseVisibility::HeadersCommitted =>
                    {
                        return Err(invalid(
                            "outcome.visibility",
                            "successful finite responses must commit headers",
                        ));
                    }
                    ActualResponseMode::Streaming
                        if !matches!(
                            input.outcome.visibility,
                            ResponseVisibility::HeadersCommitted | ResponseVisibility::BodyStarted
                        ) =>
                    {
                        return Err(invalid(
                            "outcome.visibility",
                            "successful SSE responses must commit headers or start the body",
                        ));
                    }
                    ActualResponseMode::NotFormed => {
                        return Err(invalid(
                            "outcome.actual_response_mode",
                            "SUCCESS requires a formed downstream response",
                        ));
                    }
                    ActualResponseMode::NonStreaming | ActualResponseMode::Streaming => {}
                }
                if input.operation != RequestOperation::ModelsList
                    && (input
                        .target
                        .as_ref()
                        .and_then(|target| target.source.as_ref())
                        .is_none()
                        || input.upstream.is_none())
                {
                    return Err(invalid(
                        "target",
                        "successful model execution requires target, source, and upstream facts",
                    ));
                }
            }
            RequestRecordStatus::Error | RequestRecordStatus::Cancelled => {
                if input.outcome.error.is_none() {
                    return Err(invalid(
                        "outcome.error_code",
                        "ERROR and CANCELLED require structured error facts",
                    ));
                }
                if input.usage_summary.is_some() || input.cost_summary.is_some() {
                    return Err(invalid(
                        "usage_summary",
                        "ERROR and CANCELLED cannot synthesize usage or cost summaries",
                    ));
                }
            }
        }

        if input.timing.upstream_request_sent_after_ms.is_some() && input.upstream.is_none() {
            return Err(invalid(
                "timing.upstream_request_sent_after_ms",
                "upstream timing requires upstream facts",
            ));
        }

        Ok(Self {
            request_id: input.request_id,
            client_request_id: input.client_request_id,
            api_key: input.api_key,
            client_ip: input.client_ip,
            operation: input.operation,
            downstream_protocol: input.downstream_protocol,
            stream_mode: input.stream_mode,
            downstream_method: input.downstream_method,
            downstream_request_url: input.downstream_request_url,
            requested_model_name: input.requested_model_name,
            base_requested_model_name: input.base_requested_model_name,
            resolved_patch_suffix: input.resolved_patch_suffix,
            target: input.target,
            upstream: input.upstream,
            actual_response_mode: input.actual_response_mode,
            downstream_http_status: input.downstream_http_status,
            outcome: input.outcome,
            timing: input.timing,
            usage_summary: input.usage_summary,
            cost_summary: input.cost_summary,
            _sealed: (),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid request record field `{field}`: {reason}")]
pub(crate) struct RequestRecordValidationError {
    pub(crate) field: &'static str,
    pub(crate) reason: &'static str,
}

fn invalid(field: &'static str, reason: &'static str) -> RequestRecordValidationError {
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

fn validate_target(target: Option<&TargetSnapshot>) -> Result<(), RequestRecordValidationError> {
    let Some(target) = target else {
        return Ok(());
    };
    validate_positive("target.provider.id", target.provider.id)?;
    validate_non_empty(
        "target.provider.provider_key",
        &target.provider.provider_key,
    )?;
    validate_non_empty("target.provider.name", &target.provider.name)?;
    validate_positive("target.model.id", target.model.id)?;
    validate_non_empty("target.model.name", &target.model.name)?;
    validate_non_empty(
        "target.model.real_model_name",
        &target.model.real_model_name,
    )?;

    if let Some(source) = &target.source {
        validate_positive("target.source.id", source.id)?;
        if let Some(provider_key) = &source.provider_key {
            validate_positive("target.provider_key.id", provider_key.id)?;
            validate_non_empty("target.provider_key.key_prefix", &provider_key.key_prefix)?;
            validate_non_empty("target.provider_key.key_last4", &provider_key.key_last4)?;
        }
    }
    Ok(())
}

fn validate_upstream(
    target: Option<&TargetSnapshot>,
    upstream: Option<&mut UpstreamSnapshot>,
) -> Result<(), RequestRecordValidationError> {
    let Some(upstream) = upstream else {
        return Ok(());
    };
    if target.and_then(|target| target.source.as_ref()).is_none() {
        return Err(invalid(
            "upstream",
            "upstream facts require a selected source",
        ));
    }
    if upstream.method.is_none() && upstream.request_url.is_none() && upstream.http_status.is_none()
    {
        return Err(invalid("upstream", "must contain at least one formed fact"));
    }
    if let Some(method) = &upstream.method {
        upstream.method = Some(normalize_method("upstream.method", method)?);
    }
    if let Some(status) = upstream.http_status
        && !(100..=599).contains(&status)
    {
        return Err(invalid(
            "upstream.http_status",
            "must be a valid HTTP status",
        ));
    }
    Ok(())
}

fn validate_usage(usage: Option<&UsageSummary>) -> Result<(), RequestRecordValidationError> {
    let Some(usage) = usage else {
        return Ok(());
    };
    for (field, value) in [
        ("usage_summary.total_input_tokens", usage.total_input_tokens),
        (
            "usage_summary.total_output_tokens",
            usage.total_output_tokens,
        ),
        ("usage_summary.input_text_tokens", usage.input_text_tokens),
        ("usage_summary.output_text_tokens", usage.output_text_tokens),
        ("usage_summary.input_image_tokens", usage.input_image_tokens),
        (
            "usage_summary.output_image_tokens",
            usage.output_image_tokens,
        ),
        ("usage_summary.cache_read_tokens", usage.cache_read_tokens),
        ("usage_summary.cache_write_tokens", usage.cache_write_tokens),
        ("usage_summary.reasoning_tokens", usage.reasoning_tokens),
        ("usage_summary.total_tokens", usage.total_tokens),
    ] {
        if value < 0 {
            return Err(invalid(field, "must be non-negative"));
        }
    }
    Ok(())
}

pub(crate) fn validate_actual_response(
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

fn validate_cost(cost: Option<&CostSummary>) -> Result<(), RequestRecordValidationError> {
    let Some(cost) = cost else {
        return Ok(());
    };
    if cost.estimated_cost_nanos < 0 {
        return Err(invalid(
            "cost_summary.estimated_cost_nanos",
            "must be non-negative",
        ));
    }
    validate_non_empty(
        "cost_summary.estimated_cost_currency",
        &cost.estimated_cost_currency,
    )?;
    validate_positive("cost_summary.cost_catalog_id", cost.cost_catalog_id)?;
    validate_positive(
        "cost_summary.cost_catalog_version_id",
        cost.cost_catalog_version_id,
    )?;
    if cost.snapshot.cost_catalog_id != cost.cost_catalog_id
        || cost.snapshot.cost_catalog_version_id != cost.cost_catalog_version_id
        || cost.snapshot.total_cost_nanos != cost.estimated_cost_nanos
        || cost.snapshot.currency != cost.estimated_cost_currency
    {
        return Err(invalid(
            "cost_summary.snapshot",
            "must match the cost summary headline and catalog identity",
        ));
    }
    Ok(())
}

fn normalize_method(
    field: &'static str,
    value: &str,
) -> Result<String, RequestRecordValidationError> {
    Method::from_bytes(value.as_bytes())
        .map(|method| method.as_str().to_string())
        .map_err(|_| invalid(field, "must be a valid HTTP method"))
}

fn validate_positive(field: &'static str, value: i64) -> Result<(), RequestRecordValidationError> {
    if value <= 0 {
        return Err(invalid(field, "must be positive"));
    }
    Ok(())
}

fn validate_non_empty(
    field: &'static str,
    value: &str,
) -> Result<(), RequestRecordValidationError> {
    if value.is_empty() {
        return Err(invalid(field, "must not be empty"));
    }
    Ok(())
}

fn validate_optional_non_empty(
    field: &'static str,
    value: Option<&str>,
) -> Result<(), RequestRecordValidationError> {
    if value == Some("") {
        return Err(invalid(field, "must be null rather than empty"));
    }
    Ok(())
}

fn has_upstream_timing(timing: &RequestTiming) -> bool {
    timing.upstream_request_sent_after_ms.is_some()
        || timing.upstream_response_headers_after_ms.is_some()
        || timing.upstream_first_body_chunk_after_ms.is_some()
        || timing.first_response_body_after_ms.is_some()
        || timing.first_token_after_ms.is_some()
        || timing.max_upstream_response_idle_ms.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::COST_SNAPSHOT_SCHEMA_VERSION_V1,
        service::request_evidence::normalization::normalize_url,
    };

    fn timing() -> RequestTiming {
        RequestTiming::try_new(RequestTimingInput {
            received_at: 1_700_000_000_000,
            total_duration_ms: 100,
            upstream_request_sent_after_ms: Some(10),
            upstream_response_headers_after_ms: Some(30),
            upstream_first_body_chunk_after_ms: Some(40),
            first_response_body_after_ms: Some(50),
            first_token_after_ms: Some(60),
            max_upstream_response_idle_ms: Some(20),
        })
        .expect("timing should be valid")
    }

    fn target() -> TargetSnapshot {
        TargetSnapshot {
            provider: ProviderSnapshot {
                id: 2,
                provider_key: "openai".to_string(),
                name: "OpenAI".to_string(),
            },
            model: ModelSnapshot {
                id: 3,
                name: "gpt".to_string(),
                real_model_name: "gpt-upstream".to_string(),
                model_kind: ModelKind::Chat,
            },
            source: Some(SourceSnapshot {
                id: 4,
                profile_type: UpstreamProfileType::Openai,
                base_url: normalize_url("https://api.example.com/v1"),
                upstream_protocol: UpstreamProtocol::Openai,
                selection_reason: SourceSelectionReason::ProtocolMatch,
                provider_key: Some(ProviderKeySnapshot {
                    id: 5,
                    key_prefix: "sk-a".to_string(),
                    key_last4: "last".to_string(),
                }),
            }),
        }
    }

    fn success_input() -> RequestRecordInput {
        RequestRecordInput {
            request_id: RequestRecordId::parse("2f1cc9e5-12f7-45eb-a020-71a0b742fef2")
                .expect("request id should be canonical"),
            client_request_id: Some("client-1".to_string()),
            api_key: ApiKeySnapshot {
                id: 1,
                name: "operator-key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: Some("127.0.0.1".to_string()),
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "post".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/chat/completions?token=x"),
            requested_model_name: Some("gpt".to_string()),
            base_requested_model_name: Some("gpt".to_string()),
            resolved_patch_suffix: None,
            target: Some(target()),
            upstream: Some(UpstreamSnapshot {
                method: Some("post".to_string()),
                request_url: normalize_url("https://api.example.com/v1/chat/completions?key=x"),
                http_status: Some(200),
            }),
            actual_response_mode: ActualResponseMode::NonStreaming,
            downstream_http_status: Some(200),
            outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
            timing: timing(),
            usage_summary: Some(UsageSummary {
                total_input_tokens: 10,
                total_output_tokens: 5,
                input_text_tokens: 10,
                output_text_tokens: 4,
                input_image_tokens: 0,
                output_image_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 1,
                total_tokens: 15,
            }),
            cost_summary: Some(CostSummary {
                estimated_cost_nanos: 15,
                estimated_cost_currency: "USD".to_string(),
                cost_catalog_id: 7,
                cost_catalog_version_id: 8,
                snapshot: CostSnapshot {
                    schema_version: COST_SNAPSHOT_SCHEMA_VERSION_V1,
                    cost_catalog_id: 7,
                    cost_catalog_version_id: 8,
                    total_cost_nanos: 15,
                    currency: "USD".to_string(),
                    detail_lines: Vec::new(),
                    unmatched_items: Vec::new(),
                    warnings: Vec::new(),
                },
            }),
        }
    }

    fn error_facts(code: ProxyErrorCode) -> ErrorFacts {
        ErrorFacts::try_new(code, 400, None, None, "Public failure")
            .expect("error facts should be valid")
    }

    #[test]
    fn request_record_id_requires_canonical_uuid_text() {
        assert!(RequestRecordId::parse("2F1CC9E5-12F7-45EB-A020-71A0B742FEF2").is_err());
        assert!(RequestRecordId::parse("not-a-uuid").is_err());
    }

    #[test]
    fn all_domain_enums_round_trip_using_their_database_and_api_names() {
        for operation in RequestOperation::ALL {
            let json = serde_json::to_string(&operation).expect("operation should serialize");
            assert_eq!(json, format!("\"{}\"", operation.as_str()));
            assert_eq!(
                serde_json::from_str::<RequestOperation>(&json).expect("operation should parse"),
                operation
            );
        }
        for status in RequestRecordStatus::ALL {
            let json = serde_json::to_string(&status).expect("status should serialize");
            assert_eq!(json, format!("\"{}\"", status.as_str()));
            assert_eq!(
                serde_json::from_str::<RequestRecordStatus>(&json).expect("status should parse"),
                status
            );
        }
        for mode in RequestStreamMode::ALL {
            let json = serde_json::to_string(&mode).expect("mode should serialize");
            assert_eq!(json, format!("\"{}\"", mode.as_str()));
            assert_eq!(
                serde_json::from_str::<RequestStreamMode>(&json).expect("mode should parse"),
                mode
            );
        }
        for mode in ActualResponseMode::ALL {
            let json = serde_json::to_string(&mode).expect("actual response mode should serialize");
            assert_eq!(json, format!("\"{}\"", mode.as_str()));
            assert_eq!(
                serde_json::from_str::<ActualResponseMode>(&json)
                    .expect("actual response mode should parse"),
                mode
            );
        }
        for stage in ExecutionStage::ALL {
            let json = serde_json::to_string(&stage).expect("stage should serialize");
            assert_eq!(json, format!("\"{}\"", stage.as_str()));
            assert_eq!(
                serde_json::from_str::<ExecutionStage>(&json).expect("stage should parse"),
                stage
            );
        }
        for visibility in ResponseVisibility::ALL {
            let json = serde_json::to_string(&visibility).expect("visibility should serialize");
            assert_eq!(json, format!("\"{}\"", visibility.as_str()));
            assert_eq!(
                serde_json::from_str::<ResponseVisibility>(&json).expect("visibility should parse"),
                visibility
            );
        }
        for phase in TimeoutPhase::ALL {
            let json = serde_json::to_string(&phase).expect("phase should serialize");
            assert_eq!(json, format!("\"{}\"", phase.as_str()));
            assert_eq!(
                serde_json::from_str::<TimeoutPhase>(&json).expect("phase should parse"),
                phase
            );
        }
    }

    #[test]
    fn success_error_and_cancelled_are_the_only_terminal_states() {
        let success = RequestRecord::try_new(success_input()).expect("success should be valid");
        assert_eq!(success.outcome.status, RequestRecordStatus::Success);

        let mut error = success_input();
        error.outcome = TerminalOutcome::error(
            ExecutionStage::Connect,
            ResponseVisibility::NotVisible,
            error_facts(ProxyErrorCode::UpstreamConnectError),
        )
        .expect("non-cancellation error should build");
        error.usage_summary = None;
        error.cost_summary = None;
        assert_eq!(
            RequestRecord::try_new(error)
                .expect("error should be valid")
                .outcome
                .status,
            RequestRecordStatus::Error
        );

        let mut cancelled = success_input();
        cancelled.outcome = TerminalOutcome::cancelled(
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::BodyStarted,
            error_facts(ProxyErrorCode::ClientCancelledError),
        )
        .expect("cancellation should build");
        cancelled.usage_summary = None;
        cancelled.cost_summary = None;
        assert_eq!(
            RequestRecord::try_new(cancelled)
                .expect("cancellation should be valid")
                .outcome
                .status,
            RequestRecordStatus::Cancelled
        );
    }

    #[test]
    fn terminal_outcome_rejects_error_and_cancellation_code_mismatches() {
        assert!(
            TerminalOutcome::error(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(ProxyErrorCode::ClientCancelledError),
            )
            .is_err()
        );
        assert!(
            TerminalOutcome::cancelled(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(ProxyErrorCode::InvalidRequestError),
            )
            .is_err()
        );
    }

    #[test]
    fn models_list_success_allows_only_non_streaming_gateway_facts() {
        let mut input = success_input();
        input.operation = RequestOperation::ModelsList;
        input.target = None;
        input.upstream = None;
        input.usage_summary = None;
        input.cost_summary = None;
        input.requested_model_name = None;
        input.base_requested_model_name = None;
        input.timing = RequestTiming::try_new(RequestTimingInput {
            received_at: 1_700_000_000_000,
            total_duration_ms: 2,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("gateway-only timing should build");
        assert!(RequestRecord::try_new(input.clone()).is_ok());

        input.target = Some(target());
        assert_eq!(
            RequestRecord::try_new(input)
                .expect_err("models list cannot carry target facts")
                .field,
            "request.operation"
        );
    }

    #[test]
    fn stream_mode_contract_rejects_unknown_success_and_streaming_utilities() {
        let mut unknown = success_input();
        unknown.stream_mode = RequestStreamMode::Unknown;
        assert!(RequestRecord::try_new(unknown).is_err());

        let mut utility = success_input();
        utility.operation = RequestOperation::Embedding;
        utility.stream_mode = RequestStreamMode::Streaming;
        assert!(RequestRecord::try_new(utility).is_err());
    }

    #[test]
    fn actual_response_mode_and_status_are_validated_independently_from_intent_and_visibility() {
        let mut streaming_intent_finite_response = success_input();
        streaming_intent_finite_response.stream_mode = RequestStreamMode::Streaming;
        streaming_intent_finite_response.actual_response_mode = ActualResponseMode::NonStreaming;
        streaming_intent_finite_response.downstream_http_status = Some(429);
        streaming_intent_finite_response.outcome = TerminalOutcome::error(
            ExecutionStage::Governance,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::RateLimitError,
                429,
                None,
                Some(1),
                "Rate limited",
            )
            .unwrap(),
        )
        .unwrap();
        streaming_intent_finite_response.usage_summary = None;
        streaming_intent_finite_response.cost_summary = None;
        let record = RequestRecord::try_new(streaming_intent_finite_response)
            .expect("request intent and failure visibility must not define actual response mode");
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(record.downstream_http_status, Some(429));
        assert_eq!(record.outcome.visibility, ResponseVisibility::NotVisible);

        let mut non_stream_intent_actual_sse = success_input();
        non_stream_intent_actual_sse.actual_response_mode = ActualResponseMode::Streaming;
        non_stream_intent_actual_sse.outcome.visibility = ResponseVisibility::BodyStarted;
        let record = RequestRecord::try_new(non_stream_intent_actual_sse)
            .expect("actual SSE visibility must not be rejected by finite request intent");
        assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
        assert_eq!(record.outcome.visibility, ResponseVisibility::BodyStarted);

        let mut streaming_intent_finite_success = success_input();
        streaming_intent_finite_success.stream_mode = RequestStreamMode::Streaming;
        let record = RequestRecord::try_new(streaming_intent_finite_success)
            .expect("finite success visibility must not be rejected by streaming request intent");
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(
            record.outcome.visibility,
            ResponseVisibility::HeadersCommitted
        );

        for (mode, status) in [
            (ActualResponseMode::NotFormed, Some(500)),
            (ActualResponseMode::NonStreaming, None),
            (ActualResponseMode::Streaming, None),
            (ActualResponseMode::NonStreaming, Some(99)),
            (ActualResponseMode::Streaming, Some(600)),
        ] {
            let mut input = success_input();
            input.actual_response_mode = mode;
            input.downstream_http_status = status;
            assert_eq!(
                RequestRecord::try_new(input)
                    .expect_err("invalid actual response facts must be rejected")
                    .field,
                "outcome.downstream_http_status"
            );
        }

        let mut not_formed = success_input();
        not_formed.actual_response_mode = ActualResponseMode::NotFormed;
        not_formed.downstream_http_status = None;
        assert_eq!(
            RequestRecord::try_new(not_formed)
                .expect_err("a successful request must have formed a response")
                .field,
            "outcome.actual_response_mode"
        );
    }

    #[test]
    fn successful_execution_requires_real_target_source_and_upstream_facts() {
        let mut input = success_input();
        input.upstream = None;
        assert_eq!(
            RequestRecord::try_new(input)
                .expect_err("success cannot invent missing upstream")
                .field,
            "target"
        );
    }

    #[test]
    fn failure_and_cancellation_reject_synthetic_usage_and_cost() {
        let mut input = success_input();
        input.outcome = TerminalOutcome::error(
            ExecutionStage::Transform,
            ResponseVisibility::NotVisible,
            error_facts(ProxyErrorCode::ProtocolTransformError),
        )
        .expect("error outcome should build");
        assert_eq!(
            RequestRecord::try_new(input)
                .expect_err("failure usage must remain unavailable")
                .field,
            "usage_summary"
        );
    }

    #[test]
    fn timing_computes_completed_at_and_allows_missing_non_adjacent_stages() {
        let timing = RequestTiming::try_new(RequestTimingInput {
            received_at: 1000,
            total_duration_ms: 40,
            upstream_request_sent_after_ms: Some(5),
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: Some(20),
            first_response_body_after_ms: None,
            first_token_after_ms: Some(30),
            max_upstream_response_idle_ms: Some(10),
        })
        .expect("missing inapplicable adjacent stages should remain null");

        assert_eq!(timing.completed_at, 1040);
    }

    #[test]
    fn timing_rejects_negative_out_of_bounds_reversed_and_overflow_values() {
        let invalid_inputs = [
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: -1,
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: 10,
                upstream_request_sent_after_ms: Some(11),
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: 10,
                upstream_request_sent_after_ms: Some(8),
                upstream_response_headers_after_ms: Some(7),
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: i64::MAX,
                total_duration_ms: 1,
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
        ];

        for input in invalid_inputs {
            assert!(RequestTiming::try_new(input).is_err());
        }
    }
}
