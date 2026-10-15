//! Independent current request record. No historical Source snapshot is admitted.

use super::shared::{
    invalid, normalize_method, validate_logical_model, validate_non_empty,
    validate_optional_non_empty, validate_positive,
};
use super::*;
use crate::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
    RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamOutcome,
};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetSnapshot {
    pub provider: ProviderSnapshot,
    pub model: ModelSnapshot,
    pub channel_api: Option<SelectedChannelApiSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestRecordInput {
    pub request_id: RequestRecordId,
    pub client_request_id: Option<String>,
    pub api_key: ApiKeySnapshot,
    pub client_ip: Option<String>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub stream_mode: RequestStreamMode,
    pub downstream_method: String,
    pub downstream_request_url: Option<UrlSnapshot>,
    pub requested_model_name: Option<String>,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub logical_model: Option<LogicalModelSnapshot>,
    pub target: Option<TargetSnapshot>,
    pub upstream: Option<UpstreamSnapshot>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub downstream_http_status: Option<u16>,
    pub outcome: TerminalOutcome,
    pub timing: RequestTiming,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct RequestRecord {
    facts: RequestRecordInput,
}

impl RequestRecord {
    pub fn try_new(mut input: RequestRecordInput) -> Result<Self, RequestRecordValidationError> {
        RequestRecordId::parse(input.request_id.as_str())?;
        validate_timing(&input.timing)?;
        validate_positive("identity.api_key.id", input.api_key.id)?;
        validate_positive(
            "identity.api_key.credential_id",
            input.api_key.credential_id,
        )?;
        validate_non_empty("identity.api_key.name", &input.api_key.name)?;
        validate_non_empty("identity.api_key.key_mask", &input.api_key.key_mask)?;
        if input.api_key.key_mask.len() > 128
            || input.api_key.key_mask.chars().any(char::is_control)
        {
            return Err(invalid(
                "identity.api_key.key_mask",
                "must contain bounded redacted metadata",
            ));
        }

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
        validate_logical_model(input.logical_model.as_ref())?;
        if input.logical_model.is_some() && input.requested_model_name.is_none() {
            return Err(invalid(
                "request.requested_model_name",
                "logical resolution requires a requested model name",
            ));
        }
        if input.resolved_patch_suffix.is_some()
            && (input.requested_model_name.is_none() || input.base_requested_model_name.is_none())
        {
            return Err(invalid(
                "request.resolved_patch_suffix",
                "suffix resolution requires requested and base model names",
            ));
        }

        if !matches!(
            input.operation,
            RequestOperation::Conversation
                | RequestOperation::ImageGeneration
                | RequestOperation::ImageEdit
        ) && input.stream_mode != RequestStreamMode::NonStreaming
        {
            return Err(invalid(
                "request.stream_mode",
                "non-generation operations must be NON_STREAMING",
            ));
        }
        let unknown_during_parse = matches!(
            input.operation,
            RequestOperation::Conversation
                | RequestOperation::ImageGeneration
                | RequestOperation::ImageEdit
        ) && input.outcome.stage == ExecutionStage::Parse;
        let unknown_at_image_capacity = matches!(
            input.operation,
            RequestOperation::ImageGeneration | RequestOperation::ImageEdit
        ) && input.outcome.stage == ExecutionStage::Governance
            && input
                .outcome
                .error
                .as_ref()
                .is_some_and(|error| error.code == ProxyErrorCode::ImageCapacityUnavailable);
        if input.stream_mode == RequestStreamMode::Unknown
            && (input.outcome.status == RequestRecordStatus::Success
                || !(unknown_during_parse || unknown_at_image_capacity))
        {
            return Err(invalid(
                "request.stream_mode",
                "UNKNOWN is only valid before image capacity admission or during body parsing",
            ));
        }

        validate_target(&input)?;
        validate_upstream(input.target.as_ref(), input.upstream.as_mut())?;
        validate_actual_response(input.actual_response_mode, input.downstream_http_status)?;
        let dispatched = input.timing.upstream_request_sent_after_ms.is_some();
        if !dispatched
            && (input.timing.upstream_response_headers_after_ms.is_some()
                || input.timing.upstream_first_body_chunk_after_ms.is_some()
                || input.timing.max_upstream_response_idle_ms.is_some())
        {
            return Err(invalid(
                "timing",
                "upstream response timing requires real dispatch timing",
            ));
        }
        if (input.upstream_outcome == UpstreamOutcome::NotDispatched) == dispatched {
            return Err(invalid(
                "upstream.outcome",
                "NOT_DISPATCHED must match absence of upstream dispatch timing",
            ));
        }

        match input.outcome.status {
            RequestRecordStatus::Success => {
                if !dispatched {
                    return Err(invalid(
                        "upstream.outcome",
                        "successful model execution requires a real dispatch",
                    ));
                }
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
                if input
                    .target
                    .as_ref()
                    .and_then(|target| target.channel_api.as_ref())
                    .is_none()
                    || input.upstream.is_none()
                {
                    return Err(invalid(
                        "target",
                        "successful model execution requires target, selected API, and upstream facts",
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
            }
        }

        if input.timing.upstream_request_sent_after_ms.is_some() && input.upstream.is_none() {
            return Err(invalid(
                "timing.upstream_request_sent_after_ms",
                "upstream timing requires upstream facts",
            ));
        }

        if let Some(suffix) = input.resolved_patch_suffix.as_deref() {
            if !matches!(
                input.operation,
                RequestOperation::Conversation
                    | RequestOperation::ImageGeneration
                    | RequestOperation::ImageEdit
            ) || crate::request_patch::validate_request_patch_suffix(suffix).is_err()
            {
                return Err(invalid(
                    "request.resolved_patch_suffix",
                    "must be a canonical generation Patch suffix",
                ));
            }
        }
        if let Some(error) = input.outcome.error.as_ref() {
            ErrorFacts::try_new(
                error.code,
                error.http_status,
                error.timeout_phase,
                error.retry_after_seconds,
                error.summary(),
            )?;
            if error.code.is_cancellation()
                != (input.outcome.status == RequestRecordStatus::Cancelled)
            {
                return Err(invalid(
                    "outcome.status",
                    "must match cancellation error identity",
                ));
            }
        }
        if dispatched {
            let api = input
                .target
                .as_ref()
                .and_then(|target| target.channel_api.as_ref())
                .ok_or_else(|| invalid("target.channel_api", "dispatch requires a selected API"))?;
            if api.provider_credential().is_none() {
                return Err(invalid(
                    "target.provider_credential",
                    "dispatch requires an applicable frozen credential",
                ));
            }
            if input.operation == RequestOperation::Conversation
                && !api.request_patch().is_some_and(|patch| patch.executable())
            {
                return Err(invalid(
                    "target.request_patch",
                    "generation dispatch requires an executable frozen four-layer Patch evaluation",
                ));
            }
            if input
                .upstream
                .as_ref()
                .is_none_or(|upstream| upstream.method.is_none() || upstream.request_url.is_none())
            {
                return Err(invalid(
                    "upstream",
                    "dispatch requires the actual method and target URL",
                ));
            }
        }

        Ok(Self { facts: input })
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.facts.request_id
    }
    pub fn api_key(&self) -> &ApiKeySnapshot {
        &self.facts.api_key
    }
    pub const fn operation(&self) -> RequestOperation {
        self.facts.operation
    }
    pub const fn downstream_protocol(&self) -> DownstreamProtocol {
        self.facts.downstream_protocol
    }
    pub const fn stream_mode(&self) -> RequestStreamMode {
        self.facts.stream_mode
    }
    pub fn target(&self) -> Option<&TargetSnapshot> {
        self.facts.target.as_ref()
    }
    pub fn upstream(&self) -> Option<&UpstreamSnapshot> {
        self.facts.upstream.as_ref()
    }
    pub const fn upstream_outcome(&self) -> UpstreamOutcome {
        self.facts.upstream_outcome
    }
    pub const fn actual_response_mode(&self) -> ActualResponseMode {
        self.facts.actual_response_mode
    }
    pub const fn downstream_http_status(&self) -> Option<u16> {
        self.facts.downstream_http_status
    }
    pub fn outcome(&self) -> &TerminalOutcome {
        &self.facts.outcome
    }
    pub fn timing(&self) -> &RequestTiming {
        &self.facts.timing
    }
    pub fn logical_model(&self) -> Option<&LogicalModelSnapshot> {
        self.facts.logical_model.as_ref()
    }
    pub fn facts(&self) -> &RequestRecordInput {
        &self.facts
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn into_input_for_test(self) -> RequestRecordInput {
        self.facts
    }

    pub const fn requested_model_namespace(&self) -> RequestedModelNamespace {
        if self.facts.logical_model.is_some() {
            RequestedModelNamespace::Logical
        } else {
            RequestedModelNamespace::Physical
        }
    }

    pub const fn requested_model_variant(&self) -> RequestedModelVariant {
        if self.facts.resolved_patch_suffix.is_some() {
            RequestedModelVariant::Suffix
        } else {
            RequestedModelVariant::Base
        }
    }
}

fn validate_target(input: &RequestRecordInput) -> Result<(), RequestRecordValidationError> {
    let Some(target) = input.target.as_ref() else {
        return Ok(());
    };
    validate_positive("target.provider.id", target.provider.id)?;
    validate_positive("target.provider.version_id", target.provider.version_id)?;
    validate_non_empty(
        "target.provider.provider_key",
        &target.provider.provider_key,
    )?;
    validate_non_empty("target.provider.name", &target.provider.name)?;
    validate_positive("target.model.id", target.model.id)?;
    validate_positive("target.model.version_id", target.model.version_id)?;
    validate_non_empty("target.model.name", &target.model.name)?;
    validate_non_empty(
        "target.model.real_model_name",
        &target.model.real_model_name,
    )?;
    if let Some(api) = target.channel_api.as_ref() {
        let identity = api.identity();
        match (
            api.selection_reason(),
            api.diagnostic_selection(),
            api.provider_credential(),
        ) {
            (ChannelApiSelectionReason::AdminDiagnostic, Some(proof), Some(credential)) => proof
                .validate_request(
                    identity,
                    input.operation,
                    input.stream_mode == RequestStreamMode::Streaming,
                    credential.id(),
                )
                .map_err(|_| {
                    invalid(
                        "target.diagnostic_selection",
                        "must match the immutable request and selected target",
                    )
                })?,
            (ChannelApiSelectionReason::AdminDiagnostic, _, _) => {
                return Err(invalid(
                    "target.diagnostic_selection",
                    "ADMIN_DIAGNOSTIC requires its proof and credential identity",
                ));
            }
            (_, None, _) => {}
            (_, Some(_), _) => {
                return Err(invalid(
                    "target.diagnostic_selection",
                    "is only valid for ADMIN_DIAGNOSTIC selection",
                ));
            }
        }
        if api.selection_reason() == ChannelApiSelectionReason::ProtocolMatch {
            let matching_protocol = match input.downstream_protocol {
                DownstreamProtocol::Openai => crate::enums::UpstreamProtocol::Openai,
                DownstreamProtocol::Responses => crate::enums::UpstreamProtocol::Responses,
                DownstreamProtocol::Anthropic => crate::enums::UpstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini => crate::enums::UpstreamProtocol::Gemini,
            };
            if identity.request_contract().wire_protocol() != matching_protocol {
                return Err(invalid(
                    "target.selection_reason",
                    "PROTOCOL_MATCH requires the selected wire to match the downstream protocol",
                ));
            }
        }
        if identity.provider_id() != target.provider.id
            || identity.provider_version_id() != target.provider.version_id
            || identity.model_id() != target.model.id
            || identity.model_version_id() != target.model.version_id
            || !identity
                .request_contract()
                .implemented_operations()
                .contains(&input.operation)
            || !identity
                .rules_definition()
                .is_ok_and(|rules| rules.supports_operation(input.operation))
            || (input.stream_mode == RequestStreamMode::Streaming
                && !identity
                    .rules_definition()
                    .and_then(|rules| rules.api(identity.api().api_id))
                    .map(|api| api.supports_streaming)
                    .unwrap_or(false))
        {
            return Err(invalid(
                "target.channel_api",
                "must match the frozen instance/model versions and operation",
            ));
        }
        if let Some(patch) = api.request_patch() {
            if patch.suffix() != input.resolved_patch_suffix.as_deref() {
                return Err(invalid(
                    "target.request_patch",
                    "must match the resolved requested suffix",
                ));
            }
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
    if target
        .and_then(|target| target.channel_api.as_ref())
        .is_none()
    {
        return Err(invalid("upstream", "upstream facts require a selected API"));
    }
    if upstream.method.is_none() && upstream.request_url.is_none() && upstream.http_status.is_none()
    {
        return Err(invalid("upstream", "must contain at least one formed fact"));
    }
    if let Some(method) = upstream.method.as_ref() {
        upstream.method = Some(normalize_method("upstream.method", method)?);
    }
    if let Some(url) = upstream.request_url.as_ref() {
        if !url.value().starts_with("https://") && !url.value().starts_with("http://") {
            return Err(invalid(
                "upstream.request_url",
                "must describe an absolute HTTP target",
            ));
        }
    }
    if upstream
        .http_status
        .is_some_and(|status| !(100..=599).contains(&status))
    {
        return Err(invalid(
            "upstream.http_status",
            "must be a valid HTTP status",
        ));
    }
    Ok(())
}

fn validate_timing(timing: &RequestTiming) -> Result<(), RequestRecordValidationError> {
    let validated = RequestTiming::try_new(RequestTimingInput {
        received_at: timing.received_at,
        total_duration_ms: timing.total_duration_ms,
        upstream_request_sent_at: timing.upstream_request_sent_at,
        upstream_request_sent_after_ms: timing.upstream_request_sent_after_ms,
        upstream_response_headers_after_ms: timing.upstream_response_headers_after_ms,
        upstream_first_body_chunk_after_ms: timing.upstream_first_body_chunk_after_ms,
        first_response_body_after_ms: timing.first_response_body_after_ms,
        first_token_after_ms: timing.first_token_after_ms,
        max_upstream_response_idle_ms: timing.max_upstream_response_idle_ms,
    })?;
    if validated != *timing {
        return Err(invalid(
            "timing",
            "must be a validated terminal timing snapshot",
        ));
    }
    Ok(())
}
