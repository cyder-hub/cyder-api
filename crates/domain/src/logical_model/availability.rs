//! Capability-owned Logical Model availability evidence.

use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use crate::enums::{DownstreamProtocol, RequestOperation};

use super::RequestedModelVariant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct AvailabilityCellKey {
    downstream_protocol: DownstreamProtocol,
    operation: RequestOperation,
}

impl AvailabilityCellKey {
    pub const OPENAI_CONVERSATION: Self =
        Self::new(DownstreamProtocol::Openai, RequestOperation::Conversation);
    pub const RESPONSES_CONVERSATION: Self = Self::new(
        DownstreamProtocol::Responses,
        RequestOperation::Conversation,
    );
    pub const ANTHROPIC_CONVERSATION: Self = Self::new(
        DownstreamProtocol::Anthropic,
        RequestOperation::Conversation,
    );
    pub const GEMINI_CONVERSATION: Self =
        Self::new(DownstreamProtocol::Gemini, RequestOperation::Conversation);
    pub const GEMINI_COUNT_TOKENS: Self =
        Self::new(DownstreamProtocol::Gemini, RequestOperation::CountTokens);
    pub const OPENAI_EMBEDDING: Self =
        Self::new(DownstreamProtocol::Openai, RequestOperation::Embedding);
    pub const OPENAI_RERANK: Self = Self::new(DownstreamProtocol::Openai, RequestOperation::Rerank);

    const fn new(downstream_protocol: DownstreamProtocol, operation: RequestOperation) -> Self {
        Self {
            downstream_protocol,
            operation,
        }
    }

    pub fn try_new(
        downstream_protocol: DownstreamProtocol,
        operation: RequestOperation,
    ) -> Result<Self, AvailabilityCellKeyError> {
        let supported = match operation {
            RequestOperation::Conversation => true,
            RequestOperation::ImageGeneration | RequestOperation::ImageEdit => true,
            RequestOperation::Embedding | RequestOperation::Rerank => {
                downstream_protocol == DownstreamProtocol::Openai
            }
            RequestOperation::CountTokens => downstream_protocol == DownstreamProtocol::Gemini,
        };
        supported
            .then_some(Self::new(downstream_protocol, operation))
            .ok_or(AvailabilityCellKeyError::UnsupportedCombination {
                downstream_protocol,
                operation,
            })
    }

    pub const fn downstream_protocol(self) -> DownstreamProtocol {
        self.downstream_protocol
    }
    pub const fn operation(self) -> RequestOperation {
        self.operation
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AvailabilityCellKeyWire {
    downstream_protocol: DownstreamProtocol,
    operation: RequestOperation,
}

impl<'de> Deserialize<'de> for AvailabilityCellKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = AvailabilityCellKeyWire::deserialize(deserializer)?;
        Self::try_new(wire.downstream_protocol, wire.operation).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum AvailabilityCellKeyError {
    #[error("unsupported availability cell {downstream_protocol:?}/{operation:?}")]
    UnsupportedCombination {
        downstream_protocol: DownstreamProtocol,
        operation: RequestOperation,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityCellSpec {
    pub key: AvailabilityCellKey,
    pub suffix_applicable: bool,
    pub directory_bearing: bool,
}

impl AvailabilityCellSpec {
    pub const fn is_applicable(self, variant: RequestedModelVariant) -> bool {
        match variant {
            RequestedModelVariant::Base => true,
            RequestedModelVariant::Suffix => self.suffix_applicable,
            RequestedModelVariant::Unknown => false,
        }
    }
}

pub fn availability_cell_spec(key: AvailabilityCellKey) -> AvailabilityCellSpec {
    let suffix_applicable = matches!(key.operation(), RequestOperation::Conversation);
    AvailabilityCellSpec {
        key,
        suffix_applicable,
        directory_bearing: key.operation() != RequestOperation::CountTokens,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AvailabilityStage {
    LogicalModelState,
    ApiKeyState,
    GroupAccess,
    TargetResolution,
    OperationCapability,
    ChannelApiAvailability,
    RequestPatch,
}

impl AvailabilityStage {
    pub const ALL: [Self; 7] = [
        Self::LogicalModelState,
        Self::ApiKeyState,
        Self::GroupAccess,
        Self::TargetResolution,
        Self::OperationCapability,
        Self::ChannelApiAvailability,
        Self::RequestPatch,
    ];

    pub const fn canonical_order(self) -> u8 {
        match self {
            Self::LogicalModelState => 0,
            Self::ApiKeyState => 1,
            Self::GroupAccess => 2,
            Self::TargetResolution => 3,
            Self::OperationCapability => 4,
            Self::ChannelApiAvailability => 5,
            Self::RequestPatch => 6,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AvailabilityStageStatus {
    Passed,
    Blocked,
    NotEvaluated,
    NotApplicable,
}

impl AvailabilityStageStatus {
    pub const ALL: [Self; 4] = [
        Self::Passed,
        Self::Blocked,
        Self::NotEvaluated,
        Self::NotApplicable,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AvailabilityReasonCode {
    LogicalModelEnabled,
    LogicalModelDisabled,
    ApiKeyNotSelected,
    ApiKeyActive,
    ApiKeyDisabled,
    ApiKeyExpired,
    GroupAccessNotEvaluated,
    GroupAccessAllowedByRule,
    GroupAccessDeniedByRule,
    GroupAccessAllowedByDefault,
    GroupAccessDeniedByDefault,
    GroupAccessTargetUnavailable,
    TargetResolved,
    TargetProviderMissing,
    TargetProviderDisabled,
    TargetModelMissing,
    TargetModelDisabled,
    OperationSupported,
    OperationCapabilityMissing,
    SuffixOperationNotApplicable,
    ChannelConfigInvalid,
    ChannelApiAvailable,
    ChannelApiUnavailable,
    PatchPlanExecutable,
    PatchSuffixUnavailable,
    PatchConfigurationConflict,
    PatchConfigurationInvalid,
    RequestInputRequired,
    PrerequisiteBlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AvailabilityCellConclusion {
    Executable,
    Blocked,
    NotApplicable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityStageDecision {
    pub stage: AvailabilityStage,
    pub status: AvailabilityStageStatus,
    pub reason_code: AvailabilityReasonCode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityCellResult {
    pub key: AvailabilityCellKey,
    pub conclusion: AvailabilityCellConclusion,
    pub trace: Vec<AvailabilityStageDecision>,
    pub primary_blocker: Option<AvailabilityStageDecision>,
    pub plan_executable: bool,
    pub directory_visible: bool,
    pub request_usable: Option<bool>,
    pub request_directory_visible: Option<bool>,
}
