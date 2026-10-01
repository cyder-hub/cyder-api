use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

/// Public wire protocol accepted by the gateway.
///
/// This type intentionally excludes provider identities and upstream-only
/// protocols so invalid downstream states cannot be represented.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DownstreamProtocol {
    #[default]
    Openai,
    Responses,
    Anthropic,
    Gemini,
}

impl DownstreamProtocol {
    pub const ALL: [Self; 4] = [Self::Openai, Self::Responses, Self::Anthropic, Self::Gemini];
}

/// Wire protocol used for the selected upstream provider.
///
/// Provider-specific dialects and authentication behavior belong to
/// `UpstreamRuntimeProfile`, not this protocol identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpstreamProtocol {
    #[default]
    Openai,
    Responses,
    Anthropic,
    Gemini,
}

impl UpstreamProtocol {
    pub const ALL: [Self; 4] = [Self::Openai, Self::Responses, Self::Anthropic, Self::Gemini];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpstreamOutcome {
    #[default]
    NotDispatched,
    Succeeded,
    Failed,
    Indeterminate,
}

impl UpstreamOutcome {
    pub const ALL: [Self; 4] = [
        Self::NotDispatched,
        Self::Succeeded,
        Self::Failed,
        Self::Indeterminate,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotDispatched => "NOT_DISPATCHED",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Indeterminate => "INDETERMINATE",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestOperation {
    Conversation,
    ImageGeneration,
    ImageEdit,
    Embedding,
    Rerank,
    CountTokens,
}

impl RequestOperation {
    pub const ALL: [Self; 6] = [
        Self::Conversation,
        Self::ImageGeneration,
        Self::ImageEdit,
        Self::Embedding,
        Self::Rerank,
        Self::CountTokens,
    ];

    pub const EXECUTION_ALL: [Self; 6] = Self::ALL;

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Conversation => "CONVERSATION",
            Self::ImageGeneration => "IMAGE_GENERATION",
            Self::ImageEdit => "IMAGE_EDIT",
            Self::Embedding => "EMBEDDING",
            Self::Rerank => "RERANK",
            Self::CountTokens => "COUNT_TOKENS",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestRecordStatus {
    Success,
    Error,
    Cancelled,
}

impl RequestRecordStatus {
    pub const ALL: [Self; 3] = [Self::Success, Self::Error, Self::Cancelled];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "SUCCESS",
            Self::Error => "ERROR",
            Self::Cancelled => "CANCELLED",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestStreamMode {
    Streaming,
    NonStreaming,
    Unknown,
}

impl RequestStreamMode {
    pub const ALL: [Self; 3] = [Self::Streaming, Self::NonStreaming, Self::Unknown];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "STREAMING",
            Self::NonStreaming => "NON_STREAMING",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActualResponseMode {
    NotFormed,
    NonStreaming,
    Streaming,
}

impl ActualResponseMode {
    pub const ALL: [Self; 3] = [Self::NotFormed, Self::NonStreaming, Self::Streaming];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFormed => "NOT_FORMED",
            Self::NonStreaming => "NON_STREAMING",
            Self::Streaming => "STREAMING",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStage {
    Receive,
    Authentication,
    Parse,
    Capability,
    Patch,
    Transform,
    Materialize,
    Governance,
    Connect,
    UpstreamResponse,
    DownstreamSend,
}

impl ExecutionStage {
    pub const ALL: [Self; 11] = [
        Self::Receive,
        Self::Authentication,
        Self::Parse,
        Self::Capability,
        Self::Patch,
        Self::Transform,
        Self::Materialize,
        Self::Governance,
        Self::Connect,
        Self::UpstreamResponse,
        Self::DownstreamSend,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Receive => "receive",
            Self::Authentication => "authentication",
            Self::Parse => "parse",
            Self::Capability => "capability",
            Self::Patch => "patch",
            Self::Transform => "transform",
            Self::Materialize => "materialize",
            Self::Governance => "governance",
            Self::Connect => "connect",
            Self::UpstreamResponse => "upstream_response",
            Self::DownstreamSend => "downstream_send",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutPhase {
    Connect,
    RequestSend,
    FirstByte,
    ResponseIdle,
    Total,
}

impl TimeoutPhase {
    pub const ALL: [Self; 5] = [
        Self::Connect,
        Self::RequestSend,
        Self::FirstByte,
        Self::ResponseIdle,
        Self::Total,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::RequestSend => "request_send",
            Self::FirstByte => "first_byte",
            Self::ResponseIdle => "response_idle",
            Self::Total => "total",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub enum ResponseVisibility {
    NotVisible = 0,
    HeadersCommitted = 1,
    BodyStarted = 2,
    Unknown = 3,
}

impl ResponseVisibility {
    pub const ALL: [Self; 4] = [
        Self::NotVisible,
        Self::HeadersCommitted,
        Self::BodyStarted,
        Self::Unknown,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotVisible => "not_visible",
            Self::HeadersCommitted => "headers_committed",
            Self::BodyStarted => "body_started",
            Self::Unknown => "unknown",
        }
    }

    pub const fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::NotVisible,
            1 => Self::HeadersCommitted,
            2 => Self::BodyStarted,
            3 => Self::Unknown,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyErrorCode {
    AuthenticationError,
    ApiKeyDisabledError,
    ApiKeyExpiredError,
    InvalidRequestError,
    PermissionError,
    RequestBodyTooLargeError,
    UnsupportedCapabilityError,
    RequestPatchConflictError,
    RateLimitError,
    ConcurrencyLimitError,
    QuotaExhaustedError,
    CreditBalanceExhausted,
    #[serde(rename = "service_unavailable")]
    BillingServiceUnavailable,
    #[serde(rename = "configuration_restart_required")]
    ConfigurationRestartRequiredError,
    ClientCancelledError,
    GatewayShutdownError,
    ServerError,
    ProtocolTransformError,
    ProviderConfigurationError,
    DownstreamSendError,
    UpstreamInvalidRequestError,
    UpstreamAuthenticationError,
    UpstreamRateLimitError,
    UpstreamPayloadTooLargeError,
    UpstreamTimeoutError,
    UpstreamServiceError,
    UpstreamUnexpectedStatusError,
    UpstreamConnectError,
    UpstreamRequestError,
    UpstreamResponseError,
    ImageCapacityUnavailable,
    #[serde(rename = "SENSITIVE_CONTENT_BLOCKED")]
    SensitiveContentBlocked,
    #[serde(rename = "SENSITIVE_CONTENT_RULE_CONFLICT")]
    SensitiveContentRuleConflict,
    #[serde(rename = "SENSITIVE_CONTENT_REPLACEMENT_COLLISION")]
    SensitiveContentReplacementCollision,
    #[serde(rename = "SENSITIVE_CONTENT_LIMIT_EXCEEDED")]
    SensitiveContentLimitExceeded,
    #[serde(rename = "SENSITIVE_CONTENT_POLICY_UNAVAILABLE")]
    SensitiveContentPolicyUnavailable,
    #[serde(rename = "SENSITIVE_CONTENT_BUSY")]
    SensitiveContentBusy,
    #[serde(rename = "SENSITIVE_CONTENT_PROCESSING_FAILED")]
    SensitiveContentProcessingFailed,
}

impl ProxyErrorCode {
    pub const ALL: [Self; 38] = [
        Self::AuthenticationError,
        Self::ApiKeyDisabledError,
        Self::ApiKeyExpiredError,
        Self::InvalidRequestError,
        Self::PermissionError,
        Self::RequestBodyTooLargeError,
        Self::UnsupportedCapabilityError,
        Self::RequestPatchConflictError,
        Self::RateLimitError,
        Self::ConcurrencyLimitError,
        Self::QuotaExhaustedError,
        Self::CreditBalanceExhausted,
        Self::BillingServiceUnavailable,
        Self::ConfigurationRestartRequiredError,
        Self::ClientCancelledError,
        Self::GatewayShutdownError,
        Self::ServerError,
        Self::ProtocolTransformError,
        Self::ProviderConfigurationError,
        Self::DownstreamSendError,
        Self::UpstreamInvalidRequestError,
        Self::UpstreamAuthenticationError,
        Self::UpstreamRateLimitError,
        Self::UpstreamPayloadTooLargeError,
        Self::UpstreamTimeoutError,
        Self::UpstreamServiceError,
        Self::UpstreamUnexpectedStatusError,
        Self::UpstreamConnectError,
        Self::UpstreamRequestError,
        Self::UpstreamResponseError,
        Self::ImageCapacityUnavailable,
        Self::SensitiveContentBlocked,
        Self::SensitiveContentRuleConflict,
        Self::SensitiveContentReplacementCollision,
        Self::SensitiveContentLimitExceeded,
        Self::SensitiveContentPolicyUnavailable,
        Self::SensitiveContentBusy,
        Self::SensitiveContentProcessingFailed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthenticationError => "authentication_error",
            Self::ApiKeyDisabledError => "api_key_disabled_error",
            Self::ApiKeyExpiredError => "api_key_expired_error",
            Self::InvalidRequestError => "invalid_request_error",
            Self::PermissionError => "permission_error",
            Self::RequestBodyTooLargeError => "request_body_too_large_error",
            Self::UnsupportedCapabilityError => "unsupported_capability_error",
            Self::RequestPatchConflictError => "request_patch_conflict_error",
            Self::RateLimitError => "rate_limit_error",
            Self::ConcurrencyLimitError => "concurrency_limit_error",
            Self::QuotaExhaustedError => "quota_exhausted_error",
            Self::CreditBalanceExhausted => "credit_balance_exhausted",
            Self::BillingServiceUnavailable => "service_unavailable",
            Self::ConfigurationRestartRequiredError => "configuration_restart_required",
            Self::ClientCancelledError => "client_cancelled_error",
            Self::GatewayShutdownError => "gateway_shutdown_error",
            Self::ServerError => "server_error",
            Self::ProtocolTransformError => "protocol_transform_error",
            Self::ProviderConfigurationError => "provider_configuration_error",
            Self::DownstreamSendError => "downstream_send_error",
            Self::UpstreamInvalidRequestError => "upstream_invalid_request_error",
            Self::UpstreamAuthenticationError => "upstream_authentication_error",
            Self::UpstreamRateLimitError => "upstream_rate_limit_error",
            Self::UpstreamPayloadTooLargeError => "upstream_payload_too_large_error",
            Self::UpstreamTimeoutError => "upstream_timeout_error",
            Self::UpstreamServiceError => "upstream_service_error",
            Self::UpstreamUnexpectedStatusError => "upstream_unexpected_status_error",
            Self::UpstreamConnectError => "upstream_connect_error",
            Self::UpstreamRequestError => "upstream_request_error",
            Self::UpstreamResponseError => "upstream_response_error",
            Self::ImageCapacityUnavailable => "image_capacity_unavailable",
            Self::SensitiveContentBlocked => "SENSITIVE_CONTENT_BLOCKED",
            Self::SensitiveContentRuleConflict => "SENSITIVE_CONTENT_RULE_CONFLICT",
            Self::SensitiveContentReplacementCollision => "SENSITIVE_CONTENT_REPLACEMENT_COLLISION",
            Self::SensitiveContentLimitExceeded => "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
            Self::SensitiveContentPolicyUnavailable => "SENSITIVE_CONTENT_POLICY_UNAVAILABLE",
            Self::SensitiveContentBusy => "SENSITIVE_CONTENT_BUSY",
            Self::SensitiveContentProcessingFailed => "SENSITIVE_CONTENT_PROCESSING_FAILED",
        }
    }

    pub const fn is_cancellation(self) -> bool {
        matches!(
            self,
            Self::ClientCancelledError | Self::GatewayShutdownError
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Encode, Decode)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderApiKeyMode {
    #[default]
    Queue,
    Random,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Encode, Decode)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Action {
    #[default]
    Deny,
    Allow,
}

#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default, Encode, Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuleScope {
    #[default]
    Provider,
    Model,
    LogicalModel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default, Encode, Decode)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FieldPlacement {
    #[default]
    Body,
    Header,
    Query,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default, Encode, Decode)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FieldType {
    #[default]
    Unset,
    String,
    Integer,
    Number,
    Boolean,
    JsonString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Encode, Decode)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestPatchPlacement {
    Header,
    Query,
    #[default]
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Encode, Decode)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestPatchOperation {
    #[default]
    Set,
    Remove,
}

macro_rules! closed_business_enum {
    ($name:ident, [$($variant:ident),+ $(,)?]) => {
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Encode, Decode,
        )]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: [Self; closed_business_enum!(@count $($variant),+)] = [
                $(Self::$variant),+
            ];
        }
    };
    (@count $($variant:ident),+) => {
        <[()]>::len(&[$(closed_business_enum!(@unit $variant)),+])
    };
    (@unit $variant:ident) => { () };
}

closed_business_enum!(BillingMode, [Free, Metered]);
closed_business_enum!(AccountCurrency, [Cny, Usd]);
closed_business_enum!(CostNonBillableReason, [ModelFree, CountTokens]);
closed_business_enum!(CreditAccountStatus, [Open, Closed]);
closed_business_enum!(
    CreditTransactionKind,
    [
        OpeningGrant,
        PeriodicGrant,
        ManualAdd,
        ManualDeduct,
        ManualSet,
        CostDebit,
    ]
);
closed_business_enum!(
    CreditSettlementStatus,
    [Settled, PartiallySettled, Unsettled]
);
closed_business_enum!(CreditReplenishmentMode, [FixedGrant, TopUpTo]);
closed_business_enum!(CreditReplenishmentInterval, [Daily, Weekly, Monthly]);
closed_business_enum!(FxObservationKind, [Automatic, Manual]);
closed_business_enum!(FxRateProvider, [Ecb]);
closed_business_enum!(FxRateDerivation, [Direct, Inverse, Cross]);

#[cfg(test)]
mod tests {
    use super::UpstreamProtocol;

    #[test]
    fn upstream_domains_expose_only_the_retained_protocols() {
        assert_eq!(UpstreamProtocol::ALL.len(), 4);
    }

    #[test]
    fn serde_rejects_retired_ollama_values() {
        assert!(serde_json::from_str::<UpstreamProtocol>("\"OLLAMA\"").is_err());
    }
}
