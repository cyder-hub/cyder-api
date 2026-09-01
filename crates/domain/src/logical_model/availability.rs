use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use crate::enums::{DownstreamProtocol, ModelKind, RequestOperation};

use super::RequestedModelVariant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct AvailabilityCellKey {
    downstream_protocol: DownstreamProtocol,
    operation: RequestOperation,
}

impl AvailabilityCellKey {
    pub const OPENAI_GENERATION: Self =
        Self::new(DownstreamProtocol::Openai, RequestOperation::Generation);
    pub const RESPONSES_GENERATION: Self =
        Self::new(DownstreamProtocol::Responses, RequestOperation::Generation);
    pub const ANTHROPIC_GENERATION: Self =
        Self::new(DownstreamProtocol::Anthropic, RequestOperation::Generation);
    pub const GEMINI_GENERATION: Self =
        Self::new(DownstreamProtocol::Gemini, RequestOperation::Generation);
    pub const GEMINI_COUNT_TOKENS: Self =
        Self::new(DownstreamProtocol::Gemini, RequestOperation::CountTokens);
    pub const OPENAI_EMBEDDING: Self =
        Self::new(DownstreamProtocol::Openai, RequestOperation::Embedding);
    pub const OPENAI_RERANK: Self = Self::new(DownstreamProtocol::Openai, RequestOperation::Rerank);

    pub const ALL: [Self; 7] = [
        Self::OPENAI_GENERATION,
        Self::RESPONSES_GENERATION,
        Self::ANTHROPIC_GENERATION,
        Self::GEMINI_GENERATION,
        Self::GEMINI_COUNT_TOKENS,
        Self::OPENAI_EMBEDDING,
        Self::OPENAI_RERANK,
    ];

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
        let candidate = Self::new(downstream_protocol, operation);
        if Self::ALL.contains(&candidate) {
            Ok(candidate)
        } else {
            Err(AvailabilityCellKeyError::UnsupportedCombination {
                downstream_protocol,
                operation,
            })
        }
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
    const fn new(
        key: AvailabilityCellKey,
        suffix_applicable: bool,
        directory_bearing: bool,
    ) -> Self {
        Self {
            key,
            suffix_applicable,
            directory_bearing,
        }
    }

    pub const fn is_applicable(self, variant: RequestedModelVariant) -> bool {
        match variant {
            RequestedModelVariant::Base => true,
            RequestedModelVariant::Suffix => self.suffix_applicable,
            RequestedModelVariant::Unknown => false,
        }
    }
}

const CHAT_CELLS: [AvailabilityCellSpec; 5] = [
    AvailabilityCellSpec::new(AvailabilityCellKey::OPENAI_GENERATION, true, true),
    AvailabilityCellSpec::new(AvailabilityCellKey::RESPONSES_GENERATION, true, true),
    AvailabilityCellSpec::new(AvailabilityCellKey::ANTHROPIC_GENERATION, true, true),
    AvailabilityCellSpec::new(AvailabilityCellKey::GEMINI_GENERATION, true, true),
    AvailabilityCellSpec::new(AvailabilityCellKey::GEMINI_COUNT_TOKENS, false, false),
];
const EMBEDDING_CELLS: [AvailabilityCellSpec; 1] = [AvailabilityCellSpec::new(
    AvailabilityCellKey::OPENAI_EMBEDDING,
    false,
    true,
)];
const RERANK_CELLS: [AvailabilityCellSpec; 1] = [AvailabilityCellSpec::new(
    AvailabilityCellKey::OPENAI_RERANK,
    false,
    true,
)];

pub const fn availability_cell_specs(model_kind: ModelKind) -> &'static [AvailabilityCellSpec] {
    match model_kind {
        ModelKind::Chat => &CHAT_CELLS,
        ModelKind::Embedding => &EMBEDDING_CELLS,
        ModelKind::Rerank => &RERANK_CELLS,
    }
}

pub fn availability_cell_spec(key: AvailabilityCellKey) -> &'static AvailabilityCellSpec {
    ModelKind::ALL
        .iter()
        .flat_map(|model_kind| availability_cell_specs(*model_kind))
        .find(|spec| spec.key == key)
        .expect("validated AvailabilityCellKey must have one canonical spec")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AvailabilityStage {
    LogicalModelState,
    ApiKeyState,
    LogicalAcl,
    TargetResolution,
    OperationCapability,
    SourceSelection,
    UpstreamOperation,
    ProtocolBridge,
    RequestPatch,
}

impl AvailabilityStage {
    pub const ALL: [Self; 9] = [
        Self::LogicalModelState,
        Self::ApiKeyState,
        Self::LogicalAcl,
        Self::TargetResolution,
        Self::OperationCapability,
        Self::SourceSelection,
        Self::UpstreamOperation,
        Self::ProtocolBridge,
        Self::RequestPatch,
    ];

    pub const fn canonical_order(self) -> u8 {
        match self {
            Self::LogicalModelState => 0,
            Self::ApiKeyState => 1,
            Self::LogicalAcl => 2,
            Self::TargetResolution => 3,
            Self::OperationCapability => 4,
            Self::SourceSelection => 5,
            Self::UpstreamOperation => 6,
            Self::ProtocolBridge => 7,
            Self::RequestPatch => 8,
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
    LogicalAclNotEvaluated,
    LogicalAclAllowedByRule,
    LogicalAclDeniedByRule,
    LogicalAclAllowedByDefault,
    LogicalAclDeniedByDefault,
    TargetResolved,
    TargetProviderMissing,
    TargetProviderDisabled,
    TargetModelMissing,
    TargetModelDisabled,
    TargetKindInvariant,
    OperationSupported,
    OperationModelKindMismatch,
    SuffixOperationNotApplicable,
    SourceSelected,
    SourceSelectionUnavailable,
    SourceSelectionInvariant,
    UpstreamOperationSupported,
    UpstreamOperationUnsupported,
    UpstreamProfileInvariant,
    ProtocolBridgeSupported,
    ProtocolBridgeUnsupported,
    PatchPlanExecutable,
    PatchSuffixUnavailable,
    PatchConfigurationConflict,
    PatchConfigurationInvalid,
    RequestInputRequired,
    PrerequisiteBlocked,
}

impl AvailabilityReasonCode {
    pub const ALL: [Self; 34] = [
        Self::LogicalModelEnabled,
        Self::LogicalModelDisabled,
        Self::ApiKeyNotSelected,
        Self::ApiKeyActive,
        Self::ApiKeyDisabled,
        Self::ApiKeyExpired,
        Self::LogicalAclNotEvaluated,
        Self::LogicalAclAllowedByRule,
        Self::LogicalAclDeniedByRule,
        Self::LogicalAclAllowedByDefault,
        Self::LogicalAclDeniedByDefault,
        Self::TargetResolved,
        Self::TargetProviderMissing,
        Self::TargetProviderDisabled,
        Self::TargetModelMissing,
        Self::TargetModelDisabled,
        Self::TargetKindInvariant,
        Self::OperationSupported,
        Self::OperationModelKindMismatch,
        Self::SuffixOperationNotApplicable,
        Self::SourceSelected,
        Self::SourceSelectionUnavailable,
        Self::SourceSelectionInvariant,
        Self::UpstreamOperationSupported,
        Self::UpstreamOperationUnsupported,
        Self::UpstreamProfileInvariant,
        Self::ProtocolBridgeSupported,
        Self::ProtocolBridgeUnsupported,
        Self::PatchPlanExecutable,
        Self::PatchSuffixUnavailable,
        Self::PatchConfigurationConflict,
        Self::PatchConfigurationInvalid,
        Self::RequestInputRequired,
        Self::PrerequisiteBlocked,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AvailabilityCellConclusion {
    Executable,
    Blocked,
    NotApplicable,
}

impl AvailabilityCellConclusion {
    pub const ALL: [Self; 3] = [Self::Executable, Self::Blocked, Self::NotApplicable];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r54_availability_cell_matrix_is_fixed_ordered_and_excludes_models_list() {
        let chat = availability_cell_specs(ModelKind::Chat);
        assert_eq!(
            chat.iter().map(|spec| spec.key).collect::<Vec<_>>(),
            vec![
                AvailabilityCellKey::OPENAI_GENERATION,
                AvailabilityCellKey::RESPONSES_GENERATION,
                AvailabilityCellKey::ANTHROPIC_GENERATION,
                AvailabilityCellKey::GEMINI_GENERATION,
                AvailabilityCellKey::GEMINI_COUNT_TOKENS,
            ]
        );
        assert!(
            chat[..4]
                .iter()
                .all(|spec| spec.is_applicable(RequestedModelVariant::Suffix))
        );
        assert!(!chat[4].is_applicable(RequestedModelVariant::Suffix));
        assert!(!chat[4].directory_bearing);

        let embedding = availability_cell_specs(ModelKind::Embedding);
        assert_eq!(embedding.len(), 1);
        assert_eq!(embedding[0].key, AvailabilityCellKey::OPENAI_EMBEDDING);
        assert!(!embedding[0].is_applicable(RequestedModelVariant::Suffix));

        let rerank = availability_cell_specs(ModelKind::Rerank);
        assert_eq!(rerank.len(), 1);
        assert_eq!(rerank[0].key, AvailabilityCellKey::OPENAI_RERANK);
        assert!(!rerank[0].is_applicable(RequestedModelVariant::Suffix));

        assert!(AvailabilityCellKey::ALL.iter().all(|key| {
            key.operation() != RequestOperation::ModelsList
                && availability_cell_specs(match key.operation() {
                    RequestOperation::Generation | RequestOperation::CountTokens => ModelKind::Chat,
                    RequestOperation::Embedding => ModelKind::Embedding,
                    RequestOperation::Rerank => ModelKind::Rerank,
                    RequestOperation::ModelsList => unreachable!(),
                })
                .iter()
                .any(|spec| spec.key == *key)
        }));
    }

    #[test]
    fn r54_availability_cell_key_rejects_non_contract_pairs_and_unknown_fields() {
        assert_eq!(
            AvailabilityCellKey::try_new(
                DownstreamProtocol::Anthropic,
                RequestOperation::Embedding
            ),
            Err(AvailabilityCellKeyError::UnsupportedCombination {
                downstream_protocol: DownstreamProtocol::Anthropic,
                operation: RequestOperation::Embedding,
            })
        );
        assert!(
            serde_json::from_value::<AvailabilityCellKey>(serde_json::json!({
                "downstream_protocol": "OPENAI",
                "operation": "COUNT_TOKENS"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<AvailabilityCellKey>(serde_json::json!({
                "downstream_protocol": "OPENAI",
                "operation": "GENERATION",
                "wire_family": "OPENAI"
            }))
            .is_err()
        );
        assert_eq!(
            serde_json::to_value(AvailabilityCellKey::GEMINI_COUNT_TOKENS).unwrap(),
            serde_json::json!({
                "downstream_protocol": "GEMINI",
                "operation": "COUNT_TOKENS"
            })
        );
    }

    #[test]
    fn r54_availability_stages_and_reason_codes_have_one_canonical_order() {
        assert_eq!(
            AvailabilityStage::ALL
                .iter()
                .map(|stage| stage.canonical_order())
                .collect::<Vec<_>>(),
            (0_u8..9).collect::<Vec<_>>()
        );
        assert_eq!(
            serde_json::to_value(AvailabilityStage::ALL).unwrap(),
            serde_json::json!([
                "LOGICAL_MODEL_STATE",
                "API_KEY_STATE",
                "LOGICAL_ACL",
                "TARGET_RESOLUTION",
                "OPERATION_CAPABILITY",
                "SOURCE_SELECTION",
                "UPSTREAM_OPERATION",
                "PROTOCOL_BRIDGE",
                "REQUEST_PATCH"
            ])
        );
        assert_eq!(AvailabilityReasonCode::ALL.len(), 34);
        assert_eq!(
            serde_json::to_value(AvailabilityReasonCode::ALL.as_slice()).unwrap(),
            serde_json::json!([
                "LOGICAL_MODEL_ENABLED",
                "LOGICAL_MODEL_DISABLED",
                "API_KEY_NOT_SELECTED",
                "API_KEY_ACTIVE",
                "API_KEY_DISABLED",
                "API_KEY_EXPIRED",
                "LOGICAL_ACL_NOT_EVALUATED",
                "LOGICAL_ACL_ALLOWED_BY_RULE",
                "LOGICAL_ACL_DENIED_BY_RULE",
                "LOGICAL_ACL_ALLOWED_BY_DEFAULT",
                "LOGICAL_ACL_DENIED_BY_DEFAULT",
                "TARGET_RESOLVED",
                "TARGET_PROVIDER_MISSING",
                "TARGET_PROVIDER_DISABLED",
                "TARGET_MODEL_MISSING",
                "TARGET_MODEL_DISABLED",
                "TARGET_KIND_INVARIANT",
                "OPERATION_SUPPORTED",
                "OPERATION_MODEL_KIND_MISMATCH",
                "SUFFIX_OPERATION_NOT_APPLICABLE",
                "SOURCE_SELECTED",
                "SOURCE_SELECTION_UNAVAILABLE",
                "SOURCE_SELECTION_INVARIANT",
                "UPSTREAM_OPERATION_SUPPORTED",
                "UPSTREAM_OPERATION_UNSUPPORTED",
                "UPSTREAM_PROFILE_INVARIANT",
                "PROTOCOL_BRIDGE_SUPPORTED",
                "PROTOCOL_BRIDGE_UNSUPPORTED",
                "PATCH_PLAN_EXECUTABLE",
                "PATCH_SUFFIX_UNAVAILABLE",
                "PATCH_CONFIGURATION_CONFLICT",
                "PATCH_CONFIGURATION_INVALID",
                "REQUEST_INPUT_REQUIRED",
                "PREREQUISITE_BLOCKED"
            ])
        );
        assert!(serde_json::from_str::<AvailabilityStage>("\"OTHER\"").is_err());
        assert!(serde_json::from_str::<AvailabilityStageStatus>("\"OTHER\"").is_err());
        assert!(serde_json::from_str::<AvailabilityReasonCode>("\"OTHER\"").is_err());
        assert!(serde_json::from_str::<AvailabilityCellConclusion>("\"OTHER\"").is_err());
    }

    #[test]
    fn r54_availability_cell_result_is_a_strict_typed_value_object() {
        let blocked = AvailabilityStageDecision {
            stage: AvailabilityStage::TargetResolution,
            status: AvailabilityStageStatus::Blocked,
            reason_code: AvailabilityReasonCode::TargetModelDisabled,
        };
        let result = AvailabilityCellResult {
            key: AvailabilityCellKey::OPENAI_GENERATION,
            conclusion: AvailabilityCellConclusion::Blocked,
            trace: vec![blocked],
            primary_blocker: Some(blocked),
            plan_executable: false,
            directory_visible: false,
            request_usable: None,
            request_directory_visible: None,
        };
        let mut json = serde_json::to_value(result).unwrap();
        assert_eq!(json["primary_blocker"]["stage"], "TARGET_RESOLUTION");
        json["message"] = serde_json::json!("presentation-only");
        assert!(serde_json::from_value::<AvailabilityCellResult>(json).is_err());
    }
}
