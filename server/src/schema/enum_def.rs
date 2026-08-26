use bincode::{Decode, Encode};
use diesel_derive_enum::DbEnum;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum, Default, Encode, Decode,
)]
#[db_enum(pg_type = "upstream_profile_type_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpstreamProfileType {
    #[default]
    Openai,
    OpenaiCompatible,
    Gemini,
    Vertex,
    Anthropic,
    Responses,
    GeminiOpenai,
}

impl UpstreamProfileType {
    pub const ALL: [Self; 7] = [
        Self::Openai,
        Self::OpenaiCompatible,
        Self::Gemini,
        Self::Vertex,
        Self::Anthropic,
        Self::Responses,
        Self::GeminiOpenai,
    ];
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum, Default, Encode, Decode,
)]
#[db_enum(pg_type = "reported_cost_profile_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportedCostProfile {
    #[default]
    None,
    OpenrouterUsageCostUsd,
}

impl ReportedCostProfile {
    pub const ALL: [Self; 2] = [Self::None, Self::OpenrouterUsageCostUsd];

    pub const fn is_valid_for(self, profile_type: UpstreamProfileType) -> bool {
        matches!(self, Self::None) || matches!(profile_type, UpstreamProfileType::OpenaiCompatible)
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum, Encode, Decode,
)]
#[db_enum(pg_type = "model_kind_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelKind {
    Chat,
    Embedding,
    Rerank,
}

impl ModelKind {
    pub const ALL: [Self; 3] = [Self::Chat, Self::Embedding, Self::Rerank];
}

/// Public wire protocol accepted by the gateway.
///
/// This type intentionally excludes provider identities and upstream-only
/// protocols so invalid downstream states cannot be represented.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum, Default)]
#[db_enum(pg_type = "downstream_protocol_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum, Default)]
#[db_enum(pg_type = "upstream_protocol_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum, Default)]
#[db_enum(pg_type = "upstream_outcome_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum)]
#[db_enum(pg_type = "request_operation_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestOperation {
    Generation,
    Embedding,
    Rerank,
    CountTokens,
    ModelsList,
}

impl RequestOperation {
    pub const ALL: [Self; 5] = [
        Self::Generation,
        Self::Embedding,
        Self::Rerank,
        Self::CountTokens,
        Self::ModelsList,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generation => "GENERATION",
            Self::Embedding => "EMBEDDING",
            Self::Rerank => "RERANK",
            Self::CountTokens => "COUNT_TOKENS",
            Self::ModelsList => "MODELS_LIST",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum)]
#[db_enum(pg_type = "request_record_status_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum)]
#[db_enum(pg_type = "request_stream_mode_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum)]
#[db_enum(pg_type = "actual_response_mode_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum)]
#[db_enum(pg_type = "execution_stage_enum")]
#[db_enum(value_style = "snake_case")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, DbEnum)]
#[db_enum(pg_type = "timeout_phase_enum")]
#[db_enum(value_style = "snake_case")]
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

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, DbEnum,
)]
#[repr(u8)]
#[db_enum(pg_type = "response_visibility_enum")]
#[db_enum(value_style = "snake_case")]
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

    pub(crate) const fn from_u8(value: u8) -> Self {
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
    ClientCancelledError,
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, DbEnum, Default, Encode, Decode)]
#[db_enum(pg_type = "provider_api_key_mode_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderApiKeyMode {
    #[default]
    Queue,
    Random,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, DbEnum, Default, Encode, Decode)]
#[db_enum(pg_type = "action_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Action {
    #[default]
    Deny,
    Allow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, DbEnum, Default, Encode, Decode)]
#[db_enum(pg_type = "rule_scope_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuleScope {
    #[default]
    Provider,
    Model,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, DbEnum, Default, Encode, Decode)]
#[db_enum(pg_type = "field_placement_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FieldPlacement {
    #[default]
    Body,
    Header,
    Query,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, DbEnum, Default, Encode, Decode)]
#[db_enum(pg_type = "field_type_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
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

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, DbEnum, Default, Encode, Decode,
)]
#[db_enum(pg_type = "request_patch_placement_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestPatchPlacement {
    Header,
    Query,
    #[default]
    Body,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, DbEnum, Default, Encode, Decode,
)]
#[db_enum(pg_type = "request_patch_operation_enum")]
#[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestPatchOperation {
    #[default]
    Set,
    Remove,
}

macro_rules! r76_closed_db_enum {
    ($name:ident, $pg_type:literal, [$($variant:ident),+ $(,)?]) => {
        #[derive(
            Clone,
            Copy,
            Debug,
            PartialEq,
            Eq,
            Hash,
            Serialize,
            Deserialize,
            DbEnum,
            Encode,
            Decode,
        )]
        #[db_enum(pg_type = $pg_type)]
        #[db_enum(value_style = "SCREAMING_SNAKE_CASE")]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: [Self; r76_closed_db_enum!(@count $($variant),+)] = [
                $(Self::$variant),+
            ];
        }
    };
    (@count $($variant:ident),+) => {
        <[()]>::len(&[$(r76_closed_db_enum!(@unit $variant)),+])
    };
    (@unit $variant:ident) => { () };
}

r76_closed_db_enum!(BillingMode, "billing_mode_enum", [Free, Metered]);
r76_closed_db_enum!(AccountCurrency, "account_currency_enum", [Cny, Usd]);
r76_closed_db_enum!(
    CostNonBillableReason,
    "cost_non_billable_reason_enum",
    [ModelFree, CountTokens]
);
r76_closed_db_enum!(
    CreditAccountStatus,
    "credit_account_status_enum",
    [Open, Closed]
);
r76_closed_db_enum!(
    CreditTransactionKind,
    "credit_transaction_kind_enum",
    [
        OpeningGrant,
        PeriodicGrant,
        ManualAdd,
        ManualDeduct,
        ManualSet,
        CostDebit,
    ]
);
r76_closed_db_enum!(
    CreditSettlementStatus,
    "credit_settlement_status_enum",
    [Settled, PartiallySettled, Unsettled]
);
r76_closed_db_enum!(
    CreditReplenishmentMode,
    "credit_replenishment_mode_enum",
    [FixedGrant, TopUpTo]
);
r76_closed_db_enum!(
    CreditReplenishmentInterval,
    "credit_replenishment_interval_enum",
    [Daily, Weekly, Monthly]
);
r76_closed_db_enum!(
    FxObservationKind,
    "fx_observation_kind_enum",
    [Automatic, Manual]
);
r76_closed_db_enum!(FxRateProvider, "fx_rate_provider_enum", [Ecb]);
r76_closed_db_enum!(
    FxRateDerivation,
    "fx_rate_derivation_enum",
    [Direct, Inverse, Triangulated]
);

#[cfg(test)]
mod tests {
    use super::{UpstreamProfileType, UpstreamProtocol};

    #[test]
    fn upstream_domains_expose_only_the_retained_protocols() {
        assert_eq!(UpstreamProfileType::ALL.len(), 7);
        assert_eq!(UpstreamProtocol::ALL.len(), 4);
    }

    #[test]
    fn serde_rejects_retired_ollama_values() {
        assert!(serde_json::from_str::<UpstreamProfileType>("\"OLLAMA\"").is_err());
        assert!(serde_json::from_str::<UpstreamProtocol>("\"OLLAMA\"").is_err());
    }
}
