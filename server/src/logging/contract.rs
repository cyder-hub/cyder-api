use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
    RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
};

use crate::proxy::RequestId;
use crate::service::metrics::process::{
    ProcessMetrics, RecordingComponent, RecordingFailureReason,
};

#[cfg(test)]
use super::test_observer::TestEventObserver;

pub(crate) const REQUEST_IDENTITY_FIELDS: [&str; 8] = [
    "request_id",
    "api_key_id",
    "logical_model_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "provider_api_key_id",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StrictEventSchema {
    pub(crate) event: &'static str,
    pub(crate) required_fields: &'static [&'static str],
    pub(crate) optional_fields: &'static [&'static str],
}

const OPTIONAL_REQUEST_IDENTITIES: &[&str] = &[
    "api_key_id",
    "logical_model_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "provider_api_key_id",
];

const REQUEST_RECEIVED_REQUIRED: &[&str] =
    &["request_id", "downstream_protocol", "query_param_count"];
const AUTH_ACCEPTED_REQUIRED: &[&str] = &[
    "request_id",
    "api_key_id",
    "downstream_protocol",
    "credential_position",
];
const AUTH_REJECTED_REQUIRED: &[&str] = &[
    "request_id",
    "downstream_protocol",
    "error_code",
    "stage",
    "response_visibility",
];
const PLAN_SELECTED_REQUIRED: &[&str] = &[
    "request_id",
    "api_key_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "operation",
    "resolution_namespace",
    "downstream_protocol",
    "upstream_protocol",
    "selection_reason",
];
const PLAN_SELECTED_OPTIONAL: &[&str] = &["logical_model_id", "logical_model_version_no"];
const PLAN_BUILD_FAILED_REQUIRED: &[&str] = &[
    "request_id",
    "api_key_id",
    "downstream_protocol",
    "operation",
    "failure_kind",
    "error_code",
    "stage",
];
const TRANSFORM_SUMMARY_REQUIRED: &[&str] = &[
    "request_id",
    "api_key_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "segment",
    "downstream_protocol",
    "upstream_protocol",
    "total_fact_count",
    "internal_retained_count",
    "internal_dropped_count",
    "issue_group_retained_count",
    "issue_omitted_fact_count",
    "omitted_fatal_issue_fact_count",
    "omitted_reject_issue_fact_count",
    "omitted_major_loss_issue_fact_count",
    "omitted_observation_degraded_issue_fact_count",
    "omitted_minor_loss_issue_fact_count",
    "highest_outcome",
];
const TRANSFORM_SUMMARY_OPTIONAL: &[&str] = &["logical_model_id", "provider_api_key_id"];
const TRANSFORM_FAILURE_REQUIRED: &[&str] = &[
    "request_id",
    "api_key_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "segment",
    "downstream_protocol",
    "upstream_protocol",
    "total_fact_count",
    "internal_retained_count",
    "internal_dropped_count",
    "issue_group_retained_count",
    "issue_omitted_fact_count",
    "omitted_fatal_issue_fact_count",
    "omitted_reject_issue_fact_count",
    "omitted_major_loss_issue_fact_count",
    "omitted_observation_degraded_issue_fact_count",
    "omitted_minor_loss_issue_fact_count",
    "highest_outcome",
    "failure_origin",
    "failure_phase",
    "semantic_unit",
    "reason_code",
];
const PROXY_ERROR_REQUIRED: &[&str] = &[
    "request_id",
    "downstream_protocol",
    "error_code",
    "stage",
    "response_visibility",
    "error_http_status",
    "operator_message",
];
const PROXY_ERROR_OPTIONAL: &[&str] = &[
    "api_key_id",
    "logical_model_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "provider_api_key_id",
    "timeout_phase",
    "upstream_status",
    "upstream_payload_kind",
    "upstream_captured_bytes",
    "upstream_limit_bytes",
    "upstream_truncated",
];
const HTTP_RESPONSE_READY_REQUIRED: &[&str] = &[
    "request_id",
    "downstream_protocol",
    "downstream_http_status",
    "duration_ms",
];
const REQUEST_COMPLETED_REQUIRED: &[&str] = &[
    "request_id",
    "request_status",
    "stage",
    "duration_ms",
    "downstream_protocol",
];
const REQUEST_COMPLETED_OPTIONAL: &[&str] = &[
    "api_key_id",
    "logical_model_id",
    "provider_id",
    "model_id",
    "channel_type",
    "channel_api_id",
    "provider_api_key_id",
    "operation",
    "requested_response_mode",
    "actual_response_mode",
    "downstream_http_status",
    "response_visibility",
    "upstream_protocol",
    "error_code",
];

pub(crate) const STRICT_PROXY_EVENT_SCHEMAS: [StrictEventSchema; 11] = [
    StrictEventSchema {
        event: "proxy.request_received",
        required_fields: REQUEST_RECEIVED_REQUIRED,
        optional_fields: &[],
    },
    StrictEventSchema {
        event: "auth.request_accepted",
        required_fields: AUTH_ACCEPTED_REQUIRED,
        optional_fields: &[],
    },
    StrictEventSchema {
        event: "auth.request_rejected",
        required_fields: AUTH_REJECTED_REQUIRED,
        optional_fields: &["credential_position"],
    },
    StrictEventSchema {
        event: "proxy.execution_plan_selected",
        required_fields: PLAN_SELECTED_REQUIRED,
        optional_fields: PLAN_SELECTED_OPTIONAL,
    },
    StrictEventSchema {
        event: "proxy.execution_plan_build_failed",
        required_fields: PLAN_BUILD_FAILED_REQUIRED,
        optional_fields: &[],
    },
    StrictEventSchema {
        event: "proxy.transform_summary",
        required_fields: TRANSFORM_SUMMARY_REQUIRED,
        optional_fields: TRANSFORM_SUMMARY_OPTIONAL,
    },
    StrictEventSchema {
        event: "proxy.transform_failure",
        required_fields: TRANSFORM_FAILURE_REQUIRED,
        optional_fields: TRANSFORM_SUMMARY_OPTIONAL,
    },
    StrictEventSchema {
        event: "proxy.error_response",
        required_fields: PROXY_ERROR_REQUIRED,
        optional_fields: PROXY_ERROR_OPTIONAL,
    },
    StrictEventSchema {
        event: "proxy.http_response_ready",
        required_fields: HTTP_RESPONSE_READY_REQUIRED,
        optional_fields: OPTIONAL_REQUEST_IDENTITIES,
    },
    StrictEventSchema {
        event: "proxy.stream_failure_observed",
        required_fields: PROXY_ERROR_REQUIRED,
        optional_fields: PROXY_ERROR_OPTIONAL,
    },
    StrictEventSchema {
        event: "proxy.request_completed",
        required_fields: REQUEST_COMPLETED_REQUIRED,
        optional_fields: REQUEST_COMPLETED_OPTIONAL,
    },
];

pub(crate) fn strict_event_schema(event: &str) -> Option<&'static StrictEventSchema> {
    STRICT_PROXY_EVENT_SCHEMAS
        .iter()
        .find(|schema| schema.event == event)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StructuredEventLevel {
    Debug,
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdentityAttachOutcome {
    Attached,
    AlreadyAttached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdentityAttachError {
    InvalidId,
    Conflict,
}

impl IdentityAttachError {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidId => "invalid_id",
            Self::Conflict => "conflict",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ApiKeyIdentity {
    api_key_id: i64,
}

impl ApiKeyIdentity {
    pub(crate) fn try_new(api_key_id: i64) -> Result<Self, IdentityAttachError> {
        positive_id(api_key_id)?;
        Ok(Self { api_key_id })
    }

    pub(crate) const fn api_key_id(self) -> i64 {
        self.api_key_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExecutionTargetIdentity {
    logical_model_id: Option<i64>,
    provider_id: i64,
    model_id: i64,
    channel_api: ChannelApiIdentity,
}

impl ExecutionTargetIdentity {
    pub(crate) fn try_new(
        logical_model_id: Option<i64>,
        provider_id: i64,
        model_id: i64,
        channel_api: ChannelApiIdentity,
    ) -> Result<Self, IdentityAttachError> {
        if let Some(logical_model_id) = logical_model_id {
            positive_id(logical_model_id)?;
        }
        positive_id(provider_id)?;
        positive_id(model_id)?;
        Ok(Self {
            logical_model_id,
            provider_id,
            model_id,
            channel_api,
        })
    }

    pub(crate) const fn logical_model_id(self) -> Option<i64> {
        self.logical_model_id
    }

    pub(crate) const fn provider_id(self) -> i64 {
        self.provider_id
    }

    pub(crate) const fn model_id(self) -> i64 {
        self.model_id
    }

    pub(crate) const fn channel_api(self) -> ChannelApiIdentity {
        self.channel_api
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProviderCredentialIdentity {
    provider_api_key_id: i64,
}

impl ProviderCredentialIdentity {
    pub(crate) fn try_new(provider_api_key_id: i64) -> Result<Self, IdentityAttachError> {
        positive_id(provider_api_key_id)?;
        Ok(Self {
            provider_api_key_id,
        })
    }

    pub(crate) const fn provider_api_key_id(self) -> i64 {
        self.provider_api_key_id
    }
}

fn positive_id(value: i64) -> Result<i64, IdentityAttachError> {
    if value > 0 {
        Ok(value)
    } else {
        Err(IdentityAttachError::InvalidId)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestCompletionFacts {
    pub(crate) request_status: RequestRecordStatus,
    pub(crate) stage: ExecutionStage,
    pub(crate) duration_ms: i64,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) operation: Option<RequestOperation>,
    pub(crate) requested_response_mode: Option<RequestStreamMode>,
    pub(crate) actual_response_mode: Option<ActualResponseMode>,
    pub(crate) downstream_http_status: Option<u16>,
    pub(crate) response_visibility: Option<ResponseVisibility>,
    pub(crate) upstream_protocol: Option<UpstreamProtocol>,
    pub(crate) error_code: Option<RequestCompletionError>,
}

impl RequestCompletionFacts {
    pub(crate) fn level(&self) -> StructuredEventLevel {
        request_completion_level(
            self.request_status,
            self.error_code,
            self.downstream_http_status,
        )
    }

    pub(crate) fn event_fields(&self) -> Vec<(&'static str, Option<String>)> {
        vec![
            (
                "request_status",
                Some(self.request_status.as_str().to_string()),
            ),
            ("stage", Some(self.stage.as_str().to_string())),
            ("duration_ms", Some(self.duration_ms.to_string())),
            (
                "downstream_protocol",
                Some(downstream_protocol_name(self.downstream_protocol).to_string()),
            ),
            (
                "operation",
                self.operation.map(|value| value.as_str().to_string()),
            ),
            (
                "requested_response_mode",
                self.requested_response_mode
                    .map(|value| value.as_str().to_string()),
            ),
            (
                "actual_response_mode",
                self.actual_response_mode
                    .map(|value| value.as_str().to_string()),
            ),
            (
                "downstream_http_status",
                self.downstream_http_status.map(|value| value.to_string()),
            ),
            (
                "response_visibility",
                self.response_visibility
                    .map(|value| value.as_str().to_string()),
            ),
            (
                "upstream_protocol",
                self.upstream_protocol
                    .map(|value| upstream_protocol_name(value).to_string()),
            ),
            (
                "error_code",
                self.error_code.map(|value| value.as_str().to_string()),
            ),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestCompletionError {
    Proxy(ProxyErrorCode),
    RouteNotFound,
    MethodNotAllowed,
}

impl RequestCompletionError {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Proxy(code) => code.as_str(),
            Self::RouteNotFound => "route_not_found_error",
            Self::MethodNotAllowed => "method_not_allowed_error",
        }
    }
}

pub(crate) const fn downstream_protocol_name(protocol: DownstreamProtocol) -> &'static str {
    match protocol {
        DownstreamProtocol::Openai => "openai",
        DownstreamProtocol::Responses => "responses",
        DownstreamProtocol::Anthropic => "anthropic",
        DownstreamProtocol::Gemini => "gemini",
    }
}

pub(crate) const fn upstream_protocol_name(protocol: UpstreamProtocol) -> &'static str {
    match protocol {
        UpstreamProtocol::Openai => "openai",
        UpstreamProtocol::Responses => "responses",
        UpstreamProtocol::Anthropic => "anthropic",
        UpstreamProtocol::Gemini => "gemini",
    }
}

pub(crate) fn request_completion_level(
    status: RequestRecordStatus,
    error_code: Option<RequestCompletionError>,
    downstream_http_status: Option<u16>,
) -> StructuredEventLevel {
    if matches!(
        status,
        RequestRecordStatus::Success | RequestRecordStatus::Cancelled
    ) {
        return StructuredEventLevel::Info;
    }

    match error_code {
        Some(RequestCompletionError::RouteNotFound | RequestCompletionError::MethodNotAllowed) => {
            StructuredEventLevel::Info
        }
        Some(RequestCompletionError::Proxy(
            ProxyErrorCode::AuthenticationError
            | ProxyErrorCode::ApiKeyDisabledError
            | ProxyErrorCode::ApiKeyExpiredError
            | ProxyErrorCode::InvalidRequestError
            | ProxyErrorCode::PermissionError
            | ProxyErrorCode::RequestBodyTooLargeError
            | ProxyErrorCode::UnsupportedCapabilityError
            | ProxyErrorCode::RequestPatchConflictError
            | ProxyErrorCode::SensitiveContentBlocked
            | ProxyErrorCode::SensitiveContentRuleConflict
            | ProxyErrorCode::SensitiveContentReplacementCollision
            | ProxyErrorCode::SensitiveContentLimitExceeded
            | ProxyErrorCode::SensitiveContentBusy
            | ProxyErrorCode::RateLimitError
            | ProxyErrorCode::ConcurrencyLimitError
            | ProxyErrorCode::QuotaExhaustedError
            | ProxyErrorCode::CreditBalanceExhausted
            | ProxyErrorCode::ConfigurationRestartRequiredError
            | ProxyErrorCode::ClientCancelledError
            | ProxyErrorCode::GatewayShutdownError
            | ProxyErrorCode::ImageCapacityUnavailable,
        )) => StructuredEventLevel::Info,
        Some(RequestCompletionError::Proxy(
            ProxyErrorCode::ServerError | ProxyErrorCode::SensitiveContentProcessingFailed,
        )) => StructuredEventLevel::Error,
        Some(RequestCompletionError::Proxy(
            ProxyErrorCode::BillingServiceUnavailable
            | ProxyErrorCode::SensitiveContentPolicyUnavailable
            | ProxyErrorCode::ProtocolTransformError
            | ProxyErrorCode::ProviderConfigurationError
            | ProxyErrorCode::DownstreamSendError
            | ProxyErrorCode::UpstreamInvalidRequestError
            | ProxyErrorCode::UpstreamAuthenticationError
            | ProxyErrorCode::UpstreamRateLimitError
            | ProxyErrorCode::UpstreamPayloadTooLargeError
            | ProxyErrorCode::UpstreamTimeoutError
            | ProxyErrorCode::UpstreamServiceError
            | ProxyErrorCode::UpstreamUnexpectedStatusError
            | ProxyErrorCode::UpstreamConnectError
            | ProxyErrorCode::UpstreamRequestError
            | ProxyErrorCode::UpstreamResponseError,
        )) => StructuredEventLevel::Warning,
        None if downstream_http_status.is_some_and(|status| status < 500) => {
            StructuredEventLevel::Info
        }
        None => StructuredEventLevel::Error,
    }
}

pub(crate) struct RequestObservationContext {
    request_id: RequestId,
    downstream_protocol: DownstreamProtocol,
    process_metrics: Arc<ProcessMetrics>,
    api_key: OnceLock<ApiKeyIdentity>,
    execution_target: OnceLock<ExecutionTargetIdentity>,
    provider_credential: OnceLock<ProviderCredentialIdentity>,
    completed: AtomicBool,
    #[cfg(test)]
    observer: Option<TestEventObserver>,
}

impl std::fmt::Debug for RequestObservationContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RequestObservationContext")
            .field("request_id", &self.request_id)
            .field("api_key", &self.api_key.get())
            .field("execution_target", &self.execution_target.get())
            .field("provider_credential", &self.provider_credential.get())
            .field("completed", &self.completed.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

impl RequestObservationContext {
    #[cfg(test)]
    pub(crate) fn new(request_id: RequestId) -> Self {
        Self::new_with_process_metrics(
            request_id,
            DownstreamProtocol::Openai,
            Arc::new(ProcessMetrics::new(false)),
        )
    }

    pub(crate) fn new_with_process_metrics(
        request_id: RequestId,
        downstream_protocol: DownstreamProtocol,
        process_metrics: Arc<ProcessMetrics>,
    ) -> Self {
        best_effort_process_metrics(&process_metrics, || {
            process_metrics.record_proxy_started(downstream_protocol);
        });
        Self {
            request_id,
            downstream_protocol,
            process_metrics,
            api_key: OnceLock::new(),
            execution_target: OnceLock::new(),
            provider_credential: OnceLock::new(),
            completed: AtomicBool::new(false),
            #[cfg(test)]
            observer: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(request_id: &str) -> Arc<Self> {
        Arc::new(Self::new(RequestId::from_test_value(request_id)))
    }

    #[cfg(test)]
    pub(crate) fn with_test_observer(request_id: RequestId, observer: TestEventObserver) -> Self {
        let mut context = Self::new(request_id);
        context.observer = Some(observer);
        context
    }

    #[cfg(test)]
    pub(crate) fn with_test_observer_and_process_metrics(
        request_id: RequestId,
        downstream_protocol: DownstreamProtocol,
        process_metrics: Arc<ProcessMetrics>,
        observer: TestEventObserver,
    ) -> Self {
        let mut context =
            Self::new_with_process_metrics(request_id, downstream_protocol, process_metrics);
        context.observer = Some(observer);
        context
    }

    pub(crate) fn request_id(&self) -> &str {
        self.request_id.as_str()
    }

    pub(crate) fn api_key_identity(&self) -> Option<ApiKeyIdentity> {
        self.api_key.get().copied()
    }

    pub(crate) fn execution_target_identity(&self) -> Option<ExecutionTargetIdentity> {
        self.execution_target.get().copied()
    }

    pub(crate) fn provider_credential_identity(&self) -> Option<ProviderCredentialIdentity> {
        self.provider_credential.get().copied()
    }

    pub(crate) fn attach_api_key(
        &self,
        api_key_id: i64,
    ) -> Result<IdentityAttachOutcome, IdentityAttachError> {
        let identity = ApiKeyIdentity::try_new(api_key_id)
            .inspect_err(|error| self.log_identity_rejection("api_key", *error))?;
        attach_once(&self.api_key, identity)
            .inspect_err(|error| self.log_identity_rejection("api_key", *error))
    }

    pub(crate) fn attach_execution_target(
        &self,
        logical_model_id: Option<i64>,
        provider_id: i64,
        model_id: i64,
        channel_api: ChannelApiIdentity,
    ) -> Result<IdentityAttachOutcome, IdentityAttachError> {
        let identity =
            ExecutionTargetIdentity::try_new(logical_model_id, provider_id, model_id, channel_api)
                .inspect_err(|error| self.log_identity_rejection("execution_target", *error))?;
        attach_once(&self.execution_target, identity)
            .inspect_err(|error| self.log_identity_rejection("execution_target", *error))
    }

    pub(crate) fn attach_provider_credential(
        &self,
        provider_api_key_id: i64,
    ) -> Result<IdentityAttachOutcome, IdentityAttachError> {
        let identity = ProviderCredentialIdentity::try_new(provider_api_key_id)
            .inspect_err(|error| self.log_identity_rejection("provider_credential", *error))?;
        attach_once(&self.provider_credential, identity)
            .inspect_err(|error| self.log_identity_rejection("provider_credential", *error))
    }

    pub(crate) fn identity_fields(&self) -> Vec<(&'static str, String)> {
        let mut fields = Vec::with_capacity(REQUEST_IDENTITY_FIELDS.len());
        fields.push(("request_id", self.request_id().to_string()));
        if let Some(identity) = self.api_key_identity() {
            fields.push(("api_key_id", identity.api_key_id().to_string()));
        }
        if let Some(identity) = self.execution_target_identity() {
            if let Some(logical_model_id) = identity.logical_model_id() {
                fields.push(("logical_model_id", logical_model_id.to_string()));
            }
            fields.push(("provider_id", identity.provider_id().to_string()));
            fields.push(("model_id", identity.model_id().to_string()));
            fields.push((
                "channel_type",
                identity.channel_api().channel_type.as_str().to_string(),
            ));
            fields.push((
                "channel_api_id",
                identity.channel_api().api_id.as_str().to_string(),
            ));
        }
        if let Some(identity) = self.provider_credential_identity() {
            fields.push((
                "provider_api_key_id",
                identity.provider_api_key_id().to_string(),
            ));
        }
        fields
    }

    pub(crate) fn complete(&self, facts: &RequestCompletionFacts) -> bool {
        if self
            .completed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }

        let provider_api = self
            .execution_target_identity()
            .map(|identity| (identity.provider_id(), identity.channel_api()));
        best_effort_process_metrics(&self.process_metrics, || {
            self.process_metrics
                .record_proxy_completion(facts, provider_api);
        });
        best_effort_process_metrics(&self.process_metrics, || {
            self.process_metrics
                .release_proxy_in_flight(self.downstream_protocol);
        });

        super::log_structured_event_for_context(
            self,
            facts.level(),
            "proxy.request_completed",
            &facts.event_fields(),
        );
        true
    }

    #[cfg(test)]
    pub(super) fn test_observer(&self) -> Option<&TestEventObserver> {
        self.observer.as_ref()
    }

    fn log_identity_rejection(&self, stage: &'static str, error: IdentityAttachError) {
        super::log_structured_event_for_context(
            self,
            StructuredEventLevel::Error,
            "logging.request_observation_identity_rejected",
            &[
                ("identity_stage", Some(stage.to_string())),
                ("reason_code", Some(error.as_str().to_string())),
            ],
        );
    }
}

impl Drop for RequestObservationContext {
    fn drop(&mut self) {
        if self.completed.load(Ordering::Acquire) {
            return;
        }
        best_effort_process_metrics(&self.process_metrics, || {
            self.process_metrics
                .release_proxy_in_flight(self.downstream_protocol);
        });
    }
}

fn best_effort_process_metrics(process_metrics: &ProcessMetrics, action: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).is_err() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            process_metrics.record_failure(
                RecordingComponent::Proxy,
                RecordingFailureReason::InternalError,
            );
        }));
    }
}

fn attach_once<T: Copy + Eq>(
    slot: &OnceLock<T>,
    value: T,
) -> Result<IdentityAttachOutcome, IdentityAttachError> {
    if let Some(existing) = slot.get() {
        return if *existing == value {
            Ok(IdentityAttachOutcome::AlreadyAttached)
        } else {
            Err(IdentityAttachError::Conflict)
        };
    }

    match slot.set(value) {
        Ok(()) => Ok(IdentityAttachOutcome::Attached),
        Err(value) => {
            if slot.get().is_some_and(|existing| *existing == value) {
                Ok(IdentityAttachOutcome::AlreadyAttached)
            } else {
                Err(IdentityAttachError::Conflict)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::HeaderMap;
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

    use super::*;
    use crate::{
        logging::{TestEventObserver, with_request_observation_scope},
        proxy::ProxyRequestContext,
        service::metrics::process::{ProcessMetrics, PrometheusExporter},
    };

    fn observed_context() -> (Arc<RequestObservationContext>, TestEventObserver) {
        let request_context = ProxyRequestContext::from_headers(&HeaderMap::new());
        let observer = TestEventObserver::default();
        let observation = Arc::new(RequestObservationContext::with_test_observer(
            request_context.request_id,
            observer.clone(),
        ));
        (observation, observer)
    }

    const OPENAI_CHAT_API: ChannelApiIdentity = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };

    #[test]
    fn identity_snapshots_require_positive_ids_and_are_monotonic() {
        let (context, observer) = observed_context();

        assert_eq!(
            context.attach_api_key(11),
            Ok(IdentityAttachOutcome::Attached)
        );
        assert_eq!(
            context.attach_api_key(11),
            Ok(IdentityAttachOutcome::AlreadyAttached)
        );
        assert_eq!(
            context.attach_api_key(12),
            Err(IdentityAttachError::Conflict)
        );
        assert_eq!(
            context.attach_execution_target(Some(21), 31, 41, OPENAI_CHAT_API),
            Ok(IdentityAttachOutcome::Attached)
        );
        assert_eq!(
            context.attach_provider_credential(61),
            Ok(IdentityAttachOutcome::Attached)
        );
        assert_eq!(
            context.attach_provider_credential(0),
            Err(IdentityAttachError::InvalidId)
        );

        assert_eq!(
            context.identity_fields(),
            vec![
                ("request_id", context.request_id().to_string()),
                ("api_key_id", "11".to_string()),
                ("logical_model_id", "21".to_string()),
                ("provider_id", "31".to_string()),
                ("model_id", "41".to_string()),
                ("channel_type", "OPENAI".to_string()),
                ("channel_api_id", "chat_completions".to_string()),
                ("provider_api_key_id", "61".to_string()),
            ]
        );
        assert_eq!(
            observer
                .events()
                .iter()
                .filter(|event| { event.event == "logging.request_observation_identity_rejected" })
                .count(),
            2
        );
    }

    #[test]
    fn direct_execution_target_omits_logical_model_identity() {
        let (context, _) = observed_context();
        context
            .attach_execution_target(None, 31, 41, OPENAI_CHAT_API)
            .expect("direct identity should attach");

        let fields = context.identity_fields();
        assert!(!fields.iter().any(|(key, _)| *key == "logical_model_id"));
        assert!(
            fields
                .iter()
                .any(|(key, value)| { *key == "model_id" && value == "41" })
        );
    }

    #[tokio::test]
    async fn completion_is_exactly_once_and_observed_at_central_level() {
        let (context, observer) = observed_context();
        let facts = RequestCompletionFacts {
            request_status: RequestRecordStatus::Error,
            stage: ExecutionStage::UpstreamResponse,
            duration_ms: 25,
            downstream_protocol: DownstreamProtocol::Responses,
            operation: Some(RequestOperation::Conversation),
            requested_response_mode: Some(RequestStreamMode::Streaming),
            actual_response_mode: Some(ActualResponseMode::Streaming),
            downstream_http_status: Some(502),
            response_visibility: Some(ResponseVisibility::BodyStarted),
            upstream_protocol: Some(UpstreamProtocol::Openai),
            error_code: Some(RequestCompletionError::Proxy(
                ProxyErrorCode::UpstreamServiceError,
            )),
        };

        with_request_observation_scope(Arc::clone(&context), async {
            assert!(context.complete(&facts));
            assert!(!context.complete(&facts));
        })
        .await;

        let completions = observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].level, StructuredEventLevel::Warning);
        assert_eq!(completions[0].field("request_status"), Some("ERROR"));
        assert_eq!(
            completions[0].field("error_code"),
            Some("upstream_service_error")
        );
        assert_eq!(completions[0].field("operator_message"), None);
    }

    #[test]
    fn process_metrics_share_the_completion_latch_and_release_in_flight_once() {
        let metrics = Arc::new(ProcessMetrics::new(true));
        let observer = TestEventObserver::default();
        let context = RequestObservationContext::with_test_observer_and_process_metrics(
            RequestId::from_test_value("metrics-completion-latch"),
            DownstreamProtocol::Responses,
            Arc::clone(&metrics),
            observer,
        );
        context
            .attach_execution_target(Some(21), 31, 41, OPENAI_CHAT_API)
            .expect("execution target should attach");
        let facts = RequestCompletionFacts {
            request_status: RequestRecordStatus::Error,
            stage: ExecutionStage::UpstreamResponse,
            duration_ms: 250,
            downstream_protocol: DownstreamProtocol::Responses,
            operation: Some(RequestOperation::Conversation),
            requested_response_mode: Some(RequestStreamMode::Streaming),
            actual_response_mode: Some(ActualResponseMode::Streaming),
            downstream_http_status: Some(502),
            response_visibility: Some(ResponseVisibility::BodyStarted),
            upstream_protocol: Some(UpstreamProtocol::Openai),
            error_code: Some(RequestCompletionError::Proxy(
                ProxyErrorCode::UpstreamServiceError,
            )),
        };

        assert!(context.complete(&facts));
        assert!(!context.complete(&facts));
        drop(context);

        let body = PrometheusExporter::from_process_metrics(&metrics)
            .expect("enabled metrics should build an exporter")
            .encode()
            .expect("metrics should encode");
        assert!(body.contains(
            "cyder_api_proxy_requests_started_total{downstream_protocol=\"responses\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_proxy_requests_completed_total{downstream_protocol=\"responses\",operation=\"conversation\",status=\"error\",stage=\"upstream_response\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_proxy_request_errors_total{downstream_protocol=\"responses\",stage=\"upstream_response\",error_code=\"upstream_service_error\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_proxy_request_duration_seconds_count{downstream_protocol=\"responses\",operation=\"conversation\",status=\"error\"} 1"
        ));
        assert!(
            body.contains(
                "cyder_api_proxy_requests_in_flight{downstream_protocol=\"responses\"} 0"
            )
        );
        assert!(body.contains(
            "cyder_api_provider_channel_api_requests_total{provider_id=\"31\",channel_type=\"OPENAI\",api_id=\"chat_completions\",result=\"error\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_provider_channel_api_errors_total{provider_id=\"31\",channel_type=\"OPENAI\",api_id=\"chat_completions\",error_code=\"upstream_service_error\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_provider_channel_api_request_duration_seconds_count{provider_id=\"31\",channel_type=\"OPENAI\",api_id=\"chat_completions\"} 1"
        ));
    }

    #[test]
    fn dropping_uncompleted_observation_only_releases_in_flight() {
        let metrics = Arc::new(ProcessMetrics::new(true));
        let context = RequestObservationContext::new_with_process_metrics(
            RequestId::from_test_value("metrics-drop-backstop"),
            DownstreamProtocol::Gemini,
            Arc::clone(&metrics),
        );
        drop(context);

        let body = PrometheusExporter::from_process_metrics(&metrics)
            .expect("enabled metrics should build an exporter")
            .encode()
            .expect("metrics should encode");
        assert!(
            body.contains(
                "cyder_api_proxy_requests_started_total{downstream_protocol=\"gemini\"} 1"
            )
        );
        assert!(
            body.contains("cyder_api_proxy_requests_in_flight{downstream_protocol=\"gemini\"} 0")
        );
        assert!(!body.contains("cyder_api_proxy_requests_completed_total{"));
    }

    #[test]
    fn request_completion_level_separates_controlled_and_fault_outcomes() {
        assert_eq!(
            request_completion_level(RequestRecordStatus::Success, None, Some(200)),
            StructuredEventLevel::Info
        );
        assert_eq!(
            request_completion_level(
                RequestRecordStatus::Error,
                Some(RequestCompletionError::Proxy(
                    ProxyErrorCode::RateLimitError
                )),
                Some(429),
            ),
            StructuredEventLevel::Info
        );
        assert_eq!(
            request_completion_level(
                RequestRecordStatus::Error,
                Some(RequestCompletionError::Proxy(
                    ProxyErrorCode::UpstreamTimeoutError,
                )),
                Some(504),
            ),
            StructuredEventLevel::Warning
        );
        assert_eq!(
            request_completion_level(
                RequestRecordStatus::Error,
                Some(RequestCompletionError::Proxy(ProxyErrorCode::ServerError)),
                Some(500),
            ),
            StructuredEventLevel::Error
        );
    }

    #[test]
    fn strict_proxy_event_registry_contains_the_fixed_r8_1_contract() {
        assert_eq!(STRICT_PROXY_EVENT_SCHEMAS.len(), 11);
        assert!(strict_event_schema("proxy.request_completed").is_some());
        assert!(strict_event_schema("proxy.http_response_ready").is_some());
        assert!(strict_event_schema("proxy.unregistered").is_none());
        for schema in STRICT_PROXY_EVENT_SCHEMAS {
            assert!(schema.required_fields.contains(&"request_id"));
            assert!(
                schema
                    .required_fields
                    .iter()
                    .all(|field| !schema.optional_fields.contains(field))
            );
        }

        for event in ["proxy.transform_summary", "proxy.transform_failure"] {
            let schema = strict_event_schema(event).expect("transform schema should exist");
            assert!(!schema.required_fields.contains(&"provider_api_key_id"));
            assert!(schema.optional_fields.contains(&"provider_api_key_id"));
        }
    }
}
