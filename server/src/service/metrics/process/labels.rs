#[cfg(test)]
use cyder_domain::enums::ProxyErrorCode;
use cyder_domain::{
    enums::{
        DownstreamProtocol, ExecutionStage, RequestOperation, RequestRecordStatus, UpstreamProtocol,
    },
    request_evidence::{
        GovernanceDimensionV1, GovernanceFailureKindV1, TransformOutcomeKind, TransformSegmentV3,
    },
};
use prometheus_client::encoding::EncodeLabelSet;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum ScrapeResult {
    Success,
    Unauthorized,
    Overloaded,
    Timeout,
    EncodeError,
}

impl ScrapeResult {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Unauthorized => "unauthorized",
            Self::Overloaded => "overloaded",
            Self::Timeout => "timeout",
            Self::EncodeError => "encode_error",
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum EntityMetricFamily {
    Requests,
    Errors,
    Duration,
}

impl EntityMetricFamily {
    pub(super) const ALL: [Self; 3] = [Self::Requests, Self::Errors, Self::Duration];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Requests => "requests",
            Self::Errors => "errors",
            Self::Duration => "duration",
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum RecordingComponent {
    Prometheus,
    Proxy,
    ProviderApi,
    Usage,
    Cost,
    Governance,
    Transform,
    MetricsReconciliation,
    Operations,
}

impl RecordingComponent {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Prometheus => "prometheus",
            Self::Proxy => "proxy",
            Self::ProviderApi => "provider_api",
            Self::Usage => "usage",
            Self::Cost => "cost",
            Self::Governance => "governance",
            Self::Transform => "transform",
            Self::MetricsReconciliation => "metrics_reconciliation",
            Self::Operations => "operations",
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum RecordingFailureReason {
    CounterOverflow,
    InternalError,
}

impl RecordingFailureReason {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::CounterOverflow => "counter_overflow",
            Self::InternalError => "internal_error",
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct ScrapeLabels {
    pub(super) result: &'static str,
}

impl From<ScrapeResult> for ScrapeLabels {
    fn from(value: ScrapeResult) -> Self {
        Self {
            result: value.as_str(),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct EntityBudgetLabels {
    pub(super) family: &'static str,
}

impl From<EntityMetricFamily> for EntityBudgetLabels {
    fn from(value: EntityMetricFamily) -> Self {
        Self {
            family: value.as_str(),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct RecordingFailureLabels {
    pub(super) component: &'static str,
    pub(super) reason: &'static str,
}

impl RecordingFailureLabels {
    pub(super) fn new(component: RecordingComponent, reason: RecordingFailureReason) -> Self {
        Self {
            component: component.as_str(),
            reason: reason.as_str(),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct ProtocolLabels {
    pub(super) downstream_protocol: &'static str,
}

impl From<DownstreamProtocol> for ProtocolLabels {
    fn from(value: DownstreamProtocol) -> Self {
        Self {
            downstream_protocol: downstream_protocol(value),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct CompletionLabels {
    pub(super) downstream_protocol: &'static str,
    pub(super) operation: &'static str,
    pub(super) status: &'static str,
    pub(super) stage: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct ErrorLabels {
    pub(super) downstream_protocol: &'static str,
    pub(super) stage: &'static str,
    pub(super) error_code: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct DurationLabels {
    pub(super) downstream_protocol: &'static str,
    pub(super) operation: &'static str,
    pub(super) status: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct UsageFactLabels {
    pub(super) billability: &'static str,
    pub(super) completeness: &'static str,
    pub(super) finality: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct ProviderUsageObservationLabels {
    pub(super) meter: &'static str,
    pub(super) billability: &'static str,
    pub(super) state: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct UsageQuantityLabels {
    pub(super) meter: &'static str,
    pub(super) billability: &'static str,
    pub(super) source: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct CostFactLabels {
    pub(super) billing_mode: &'static str,
    pub(super) rating_status: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct CostAmountLabels {
    pub(super) currency: String,
    pub(super) amount_kind: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct GovernanceDimensionLabels {
    pub(super) dimension: &'static str,
}

impl From<GovernanceDimensionV1> for GovernanceDimensionLabels {
    fn from(value: GovernanceDimensionV1) -> Self {
        Self {
            dimension: governance_dimension(value),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct GovernanceFailureLabels {
    pub(super) failure: &'static str,
}

impl From<GovernanceFailureKindV1> for GovernanceFailureLabels {
    fn from(value: GovernanceFailureKindV1) -> Self {
        Self {
            failure: governance_failure(value),
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct TransformLabels {
    pub(super) downstream_protocol: &'static str,
    pub(super) upstream_protocol: &'static str,
    pub(super) segment: &'static str,
    pub(super) outcome: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct ReconciliationTickLabels {
    pub(super) result: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub(super) struct ReconciliationRecordLabels {
    pub(super) outcome: &'static str,
}

pub(super) const fn downstream_protocol(value: DownstreamProtocol) -> &'static str {
    match value {
        DownstreamProtocol::Openai => "openai",
        DownstreamProtocol::Responses => "responses",
        DownstreamProtocol::Anthropic => "anthropic",
        DownstreamProtocol::Gemini => "gemini",
    }
}

pub(super) const fn upstream_protocol(value: UpstreamProtocol) -> &'static str {
    match value {
        UpstreamProtocol::Openai => "openai",
        UpstreamProtocol::Responses => "responses",
        UpstreamProtocol::Anthropic => "anthropic",
        UpstreamProtocol::Gemini => "gemini",
    }
}

pub(super) const fn operation(value: Option<RequestOperation>) -> &'static str {
    match value {
        Some(RequestOperation::Conversation) => "conversation",
        Some(RequestOperation::ImageGeneration) => "image_generation",
        Some(RequestOperation::ImageEdit) => "image_edit",
        Some(RequestOperation::Embedding) => "embedding",
        Some(RequestOperation::Rerank) => "rerank",
        Some(RequestOperation::CountTokens) => "count_tokens",
        None => "unresolved",
    }
}

pub(super) const fn request_status(value: RequestRecordStatus) -> &'static str {
    match value {
        RequestRecordStatus::Success => "success",
        RequestRecordStatus::Error => "error",
        RequestRecordStatus::Cancelled => "cancelled",
    }
}

pub(super) const fn execution_stage(value: ExecutionStage) -> &'static str {
    value.as_str()
}

#[cfg(test)]
pub(super) const fn proxy_error_code(value: Option<ProxyErrorCode>) -> &'static str {
    match value {
        Some(value) => value.as_str(),
        None => "unclassified",
    }
}

pub(super) const fn governance_dimension(value: GovernanceDimensionV1) -> &'static str {
    match value {
        GovernanceDimensionV1::UserEnabled => "user_enabled",
        GovernanceDimensionV1::Rpm => "rpm",
        GovernanceDimensionV1::Concurrency => "concurrency",
        GovernanceDimensionV1::DailyRequests => "daily_requests",
        GovernanceDimensionV1::DailyTokens => "daily_tokens",
        GovernanceDimensionV1::MonthlyTokens => "monthly_tokens",
    }
}

pub(super) const fn governance_failure(value: GovernanceFailureKindV1) -> &'static str {
    match value {
        GovernanceFailureKindV1::RuntimeStateUnavailable => "runtime_state_unavailable",
    }
}

pub(super) const fn transform_segment(value: TransformSegmentV3) -> &'static str {
    match value {
        TransformSegmentV3::Request => "request",
        TransformSegmentV3::NonStreamResponse => "non_stream_response",
        TransformSegmentV3::StreamResponse => "stream_response",
    }
}

pub(super) const fn transform_outcome(value: TransformOutcomeKind) -> &'static str {
    value.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_adapters_emit_only_frozen_metric_values() {
        assert_eq!(
            DownstreamProtocol::ALL.map(downstream_protocol),
            ["openai", "responses", "anthropic", "gemini"]
        );
        assert_eq!(
            RequestOperation::ALL.map(|value| operation(Some(value))),
            [
                "conversation",
                "image_generation",
                "image_edit",
                "embedding",
                "rerank",
                "count_tokens",
            ]
        );
        assert_eq!(operation(None), "unresolved");
        assert_eq!(proxy_error_code(None), "unclassified");
    }
}
