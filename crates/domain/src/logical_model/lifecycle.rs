use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    enums::ModelKind,
    logical_model::{
        LogicalModel, LogicalModelTargetSwitchPlan, LogicalModelValidationError,
        LogicalPublicNameImpactOperation, LogicalPublicNameImpactRootKind,
        LogicalPublicNameImpactV2, normalize_logical_model_name,
    },
    model::Model,
};

pub const LIFECYCLE_CONTRACT_VERSION: u16 = 3;
pub const LIFECYCLE_V1_CONTRACT_VERSION: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleOperation {
    QuickPublish,
    TargetSwitch,
    DeleteLogicalModel,
    DeleteModel,
    DeleteProvider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleRootKind {
    LogicalModel,
    Model,
    Provider,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleRoot {
    pub kind: LifecycleRootKind,
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleProviderState {
    pub id: i64,
    pub provider_key: String,
    pub provider_name: String,
    pub is_enabled: bool,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecyclePhysicalModelState {
    pub id: i64,
    pub provider_id: i64,
    pub model_name: String,
    pub model_kind: ModelKind,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleLogicalModelState {
    pub id: i64,
    pub name: String,
    pub model_kind: ModelKind,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub revision: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleApiKeyState {
    pub id: i64,
    pub name: String,
    pub is_enabled: bool,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleAclRuleState {
    pub id: i64,
    pub api_key_id: i64,
    pub logical_model_id: i64,
    pub is_enabled: bool,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleDependentKind {
    ProviderCredential,
    RequestPatchVariant,
    RequestPatchRule,
    ModelRateCardReference,
}

impl LifecycleDependentKind {
    const fn canonical_order(self) -> u8 {
        match self {
            Self::ProviderCredential => 1,
            Self::RequestPatchVariant => 2,
            Self::RequestPatchRule => 3,
            Self::ModelRateCardReference => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleDependentState {
    pub kind: LifecycleDependentKind,
    pub id: i64,
    pub owner_id: i64,
    pub related_id: Option<i64>,
    pub revision: Option<i64>,
    pub is_enabled: Option<bool>,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleTargetTransition {
    pub logical_model_id: i64,
    pub current_target_model_id: i64,
    pub requested_target_model_id: i64,
    pub expected_revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleStateProjectionInput {
    pub operation: LifecycleOperation,
    pub root: LifecycleRoot,
    pub target_transition: Option<LifecycleTargetTransition>,
    pub providers: Vec<LifecycleProviderState>,
    pub physical_models: Vec<LifecyclePhysicalModelState>,
    pub logical_models: Vec<LifecycleLogicalModelState>,
    pub api_keys: Vec<LifecycleApiKeyState>,
    pub acl_rules: Vec<LifecycleAclRuleState>,
    pub dependents: Vec<LifecycleDependentState>,
    pub public_names: Vec<String>,
}

/// Server-owned, canonical lifecycle state used by preview and apply.
///
/// Construction validates all identities and sorts every collection before the
/// value can be fingerprinted. It intentionally contains no credential or
/// free-form description fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LifecycleStateProjectionV1 {
    contract_version: u16,
    operation: LifecycleOperation,
    root: LifecycleRoot,
    target_transition: Option<LifecycleTargetTransition>,
    providers: Vec<LifecycleProviderState>,
    physical_models: Vec<LifecyclePhysicalModelState>,
    logical_models: Vec<LifecycleLogicalModelState>,
    api_keys: Vec<LifecycleApiKeyState>,
    acl_rules: Vec<LifecycleAclRuleState>,
    dependents: Vec<LifecycleDependentState>,
    public_names: Vec<String>,
}

impl LifecycleStateProjectionV1 {
    pub fn try_new(
        mut input: LifecycleStateProjectionInput,
    ) -> Result<Self, LifecycleValidationError> {
        validate_positive_id("root.id", input.root.id)?;
        validate_operation_root(
            input.operation,
            input.root.kind,
            input.target_transition.as_ref(),
        )?;

        input.providers.sort_by_key(|value| value.id);
        input.physical_models.sort_by_key(|value| value.id);
        input.logical_models.sort_by_key(|value| value.id);
        input.api_keys.sort_by_key(|value| value.id);
        input.acl_rules.sort_by_key(|value| value.id);
        input.dependents.sort_by_key(|value| {
            (
                value.kind.canonical_order(),
                value.id,
                value.owner_id,
                value.related_id,
            )
        });
        input
            .public_names
            .sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));

        validate_provider_states(&input.providers)?;
        validate_physical_model_states(&input.physical_models, &input.providers)?;
        validate_logical_model_states(&input.logical_models, &input.physical_models)?;
        validate_api_key_states(&input.api_keys)?;
        validate_acl_states(&input.acl_rules, &input.api_keys, &input.logical_models)?;
        validate_dependent_states(&input.dependents)?;
        validate_public_names(&input.public_names, &input.logical_models)?;
        validate_root_presence(
            &input.root,
            &input.providers,
            &input.physical_models,
            &input.logical_models,
        )?;
        validate_target_transition(
            &input.root,
            input.target_transition.as_ref(),
            &input.logical_models,
            &input.physical_models,
        )?;

        Ok(Self {
            contract_version: LIFECYCLE_V1_CONTRACT_VERSION,
            operation: input.operation,
            root: input.root,
            target_transition: input.target_transition,
            providers: input.providers,
            physical_models: input.physical_models,
            logical_models: input.logical_models,
            api_keys: input.api_keys,
            acl_rules: input.acl_rules,
            dependents: input.dependents,
            public_names: input.public_names,
        })
    }

    pub const fn contract_version(&self) -> u16 {
        self.contract_version
    }

    pub const fn operation(&self) -> LifecycleOperation {
        self.operation
    }

    pub const fn root(&self) -> &LifecycleRoot {
        &self.root
    }

    pub const fn target_transition(&self) -> Option<&LifecycleTargetTransition> {
        self.target_transition.as_ref()
    }

    pub fn providers(&self) -> &[LifecycleProviderState] {
        &self.providers
    }

    pub fn physical_models(&self) -> &[LifecyclePhysicalModelState] {
        &self.physical_models
    }

    pub fn logical_models(&self) -> &[LifecycleLogicalModelState] {
        &self.logical_models
    }

    pub fn api_keys(&self) -> &[LifecycleApiKeyState] {
        &self.api_keys
    }

    pub fn acl_rules(&self) -> &[LifecycleAclRuleState] {
        &self.acl_rules
    }

    pub fn dependents(&self) -> &[LifecycleDependentState] {
        &self.dependents
    }

    pub fn public_names(&self) -> &[String] {
        &self.public_names
    }

    pub fn acl_rule_count(&self) -> usize {
        self.acl_rules.len()
    }

    pub fn enabled_acl_rule_count(&self) -> usize {
        self.acl_rules
            .iter()
            .filter(|rule| rule.is_enabled && rule.deleted_at.is_none())
            .count()
    }

    pub fn affected_api_key_count(&self) -> usize {
        self.api_keys.len()
    }

    pub fn requires_expanded_confirmation(&self) -> bool {
        !self.logical_models.is_empty()
            || !self.acl_rules.is_empty()
            || !self.public_names.is_empty()
    }

    pub fn fingerprint(&self) -> Result<LifecycleStateFingerprint, LifecycleFingerprintError> {
        let encoded = serde_json::to_vec(self).map_err(LifecycleFingerprintError::Serialize)?;
        Ok(LifecycleStateFingerprint(Sha256::digest(encoded).into()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleStateProjectionV3Input {
    pub operation: LifecycleOperation,
    pub root: LifecycleRoot,
    pub target_transition: Option<LifecycleTargetTransition>,
    pub providers: Vec<LifecycleProviderState>,
    pub physical_models: Vec<LifecyclePhysicalModelState>,
    pub logical_models: Vec<LifecycleLogicalModelState>,
    pub api_keys: Vec<LifecycleApiKeyState>,
    pub acl_rules: Vec<LifecycleAclRuleState>,
    pub dependents: Vec<LifecycleDependentState>,
    pub public_name_impact: LogicalPublicNameImpactV2,
}

/// Lifecycle contract V3. V1 remains a recognizable historical shape, but only
/// this projection may be accepted by current Apply endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LifecycleStateProjectionV3 {
    contract_version: u16,
    operation: LifecycleOperation,
    root: LifecycleRoot,
    target_transition: Option<LifecycleTargetTransition>,
    providers: Vec<LifecycleProviderState>,
    physical_models: Vec<LifecyclePhysicalModelState>,
    logical_models: Vec<LifecycleLogicalModelState>,
    api_keys: Vec<LifecycleApiKeyState>,
    acl_rules: Vec<LifecycleAclRuleState>,
    dependents: Vec<LifecycleDependentState>,
    public_name_impact: LogicalPublicNameImpactV2,
}

impl LifecycleStateProjectionV3 {
    pub fn try_new(
        mut input: LifecycleStateProjectionV3Input,
    ) -> Result<Self, LifecycleValidationError> {
        validate_positive_id("root.id", input.root.id)?;
        validate_operation_root(
            input.operation,
            input.root.kind,
            input.target_transition.as_ref(),
        )?;

        input.providers.sort_by_key(|value| value.id);
        input.physical_models.sort_by_key(|value| value.id);
        input.logical_models.sort_by_key(|value| value.id);
        input.api_keys.sort_by_key(|value| value.id);
        input.acl_rules.sort_by_key(|value| value.id);
        input.dependents.sort_by_key(|value| {
            (
                value.kind.canonical_order(),
                value.id,
                value.owner_id,
                value.related_id,
            )
        });

        validate_provider_states(&input.providers)?;
        validate_physical_model_states(&input.physical_models, &input.providers)?;
        validate_logical_model_states(&input.logical_models, &input.physical_models)?;
        validate_api_key_states(&input.api_keys)?;
        validate_acl_states(&input.acl_rules, &input.api_keys, &input.logical_models)?;
        validate_dependent_states(&input.dependents)?;
        validate_root_presence(
            &input.root,
            &input.providers,
            &input.physical_models,
            &input.logical_models,
        )?;
        validate_target_transition(
            &input.root,
            input.target_transition.as_ref(),
            &input.logical_models,
            &input.physical_models,
        )?;
        validate_public_name_impact_alignment(
            input.operation,
            &input.root,
            &input.public_name_impact,
        )?;

        Ok(Self {
            contract_version: LIFECYCLE_CONTRACT_VERSION,
            operation: input.operation,
            root: input.root,
            target_transition: input.target_transition,
            providers: input.providers,
            physical_models: input.physical_models,
            logical_models: input.logical_models,
            api_keys: input.api_keys,
            acl_rules: input.acl_rules,
            dependents: input.dependents,
            public_name_impact: input.public_name_impact,
        })
    }

    pub const fn contract_version(&self) -> u16 {
        self.contract_version
    }

    pub const fn operation(&self) -> LifecycleOperation {
        self.operation
    }

    pub const fn root(&self) -> &LifecycleRoot {
        &self.root
    }

    pub const fn target_transition(&self) -> Option<&LifecycleTargetTransition> {
        self.target_transition.as_ref()
    }

    pub fn providers(&self) -> &[LifecycleProviderState] {
        &self.providers
    }

    pub fn physical_models(&self) -> &[LifecyclePhysicalModelState] {
        &self.physical_models
    }

    pub fn logical_models(&self) -> &[LifecycleLogicalModelState] {
        &self.logical_models
    }

    pub fn api_keys(&self) -> &[LifecycleApiKeyState] {
        &self.api_keys
    }

    pub fn acl_rules(&self) -> &[LifecycleAclRuleState] {
        &self.acl_rules
    }

    pub fn dependents(&self) -> &[LifecycleDependentState] {
        &self.dependents
    }

    pub const fn public_name_impact(&self) -> &LogicalPublicNameImpactV2 {
        &self.public_name_impact
    }

    pub fn acl_rule_count(&self) -> usize {
        self.acl_rules.len()
    }

    pub fn enabled_acl_rule_count(&self) -> usize {
        self.acl_rules
            .iter()
            .filter(|rule| rule.is_enabled && rule.deleted_at.is_none())
            .count()
    }

    pub fn affected_api_key_count(&self) -> usize {
        self.api_keys.len()
    }

    pub fn requires_expanded_confirmation(&self) -> bool {
        !self.logical_models.is_empty()
            || !self.acl_rules.is_empty()
            || self.public_name_impact.families_changed()
    }

    pub fn fingerprint(&self) -> Result<LifecycleStateFingerprint, LifecycleFingerprintError> {
        let encoded = serde_json::to_vec(self).map_err(LifecycleFingerprintError::Serialize)?;
        Ok(LifecycleStateFingerprint(Sha256::digest(encoded).into()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct LifecycleStateFingerprint([u8; 32]);

impl LifecycleStateFingerprint {
    pub const fn from_bytes(value: [u8; 32]) -> Self {
        Self(value)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn as_hex(&self) -> String {
        format!("{:x}", self)
    }

    pub fn parse_hex(value: &str) -> Result<Self, LifecycleFingerprintError> {
        if value.len() != 64 {
            return Err(LifecycleFingerprintError::InvalidHex);
        }
        let mut bytes = [0_u8; 32];
        for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
            bytes[index] = (decode_nibble(pair[0])? << 4) | decode_nibble(pair[1])?;
        }
        Ok(Self(bytes))
    }

    pub fn parse_for_contract(
        contract_version: u16,
        value: &str,
    ) -> Result<Self, LifecycleFingerprintError> {
        if contract_version != LIFECYCLE_CONTRACT_VERSION {
            return Err(LifecycleFingerprintError::UnsupportedContractVersion {
                actual: contract_version,
            });
        }
        Self::parse_hex(value)
    }
}

impl fmt::Debug for LifecycleStateFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("LifecycleStateFingerprint")
            .field(&self.as_hex())
            .finish()
    }
}

impl fmt::LowerHex for LifecycleStateFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for LifecycleStateFingerprint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_hex())
    }
}

impl<'de> Deserialize<'de> for LifecycleStateFingerprint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::parse_hex(&String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickPublishPlan {
    Create {
        name: String,
        target_model_id: i64,
        model_kind: ModelKind,
    },
    Unchanged {
        logical_model_id: i64,
        revision: i64,
    },
    SwitchRequiresConfirmation {
        logical_model_id: i64,
        current_target_model_id: i64,
        requested_target_model_id: i64,
        expected_revision: i64,
    },
}

pub fn plan_quick_publish(
    requested_name: Option<String>,
    target: &Model,
    existing: Option<&LogicalModel>,
) -> Result<QuickPublishPlan, LogicalModelValidationError> {
    if target.deleted_at.is_some() {
        return Err(LogicalModelValidationError::TargetModelDeleted);
    }
    let name =
        normalize_logical_model_name(requested_name.unwrap_or_else(|| target.model_name.clone()))?;
    let Some(existing) = existing else {
        return Ok(QuickPublishPlan::Create {
            name,
            target_model_id: target.id,
            model_kind: target.model_kind.clone(),
        });
    };
    if existing.name != name {
        return Err(LogicalModelValidationError::TargetModelMismatch);
    }
    match existing.plan_target_switch(target, existing.revision)? {
        LogicalModelTargetSwitchPlan::Unchanged => Ok(QuickPublishPlan::Unchanged {
            logical_model_id: existing.id,
            revision: existing.revision,
        }),
        LogicalModelTargetSwitchPlan::Changed { .. } => {
            Ok(QuickPublishPlan::SwitchRequiresConfirmation {
                logical_model_id: existing.id,
                current_target_model_id: existing.target_model_id,
                requested_target_model_id: target.id,
                expected_revision: existing.revision,
            })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleApplyReceipt {
    pub operation: LifecycleOperation,
    pub root: LifecycleRoot,
    pub affected_provider_ids: Vec<i64>,
    pub affected_model_ids: Vec<i64>,
    pub affected_logical_model_ids: Vec<i64>,
    pub affected_acl_rule_ids: Vec<i64>,
    pub affected_api_key_ids: Vec<i64>,
    pub resulting_logical_revision: Option<i64>,
    pub committed_at: i64,
}

impl LifecycleApplyReceipt {
    pub fn try_new(mut value: Self) -> Result<Self, LifecycleValidationError> {
        validate_positive_id("receipt.root.id", value.root.id)?;
        validate_non_negative("receipt.committed_at", value.committed_at)?;
        if let Some(revision) = value.resulting_logical_revision {
            validate_non_negative("receipt.resulting_logical_revision", revision)?;
        }
        sort_unique_ids(
            "receipt.affected_provider_ids",
            &mut value.affected_provider_ids,
        )?;
        sort_unique_ids("receipt.affected_model_ids", &mut value.affected_model_ids)?;
        sort_unique_ids(
            "receipt.affected_logical_model_ids",
            &mut value.affected_logical_model_ids,
        )?;
        sort_unique_ids(
            "receipt.affected_acl_rule_ids",
            &mut value.affected_acl_rule_ids,
        )?;
        sort_unique_ids(
            "receipt.affected_api_key_ids",
            &mut value.affected_api_key_ids,
        )?;
        Ok(value)
    }
}

#[derive(Debug, Error)]
pub enum LifecycleFingerprintError {
    #[error("lifecycle fingerprint must be 64 lowercase hexadecimal characters")]
    InvalidHex,
    #[error(
        "unsupported lifecycle contract version {actual}; expected {LIFECYCLE_CONTRACT_VERSION}"
    )]
    UnsupportedContractVersion { actual: u16 },
    #[error("lifecycle fingerprint canonical serialization failed")]
    Serialize(#[source] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LifecycleValidationError {
    #[error("{field} must be a positive identifier")]
    InvalidId { field: &'static str },
    #[error("{field} must not be negative")]
    InvalidNonNegative { field: &'static str },
    #[error("{field} must not be empty")]
    EmptyText { field: &'static str },
    #[error("{field} contains duplicate identity {id}")]
    DuplicateId { field: &'static str, id: i64 },
    #[error("dependents contains a duplicate typed identity")]
    DuplicateDependent,
    #[error("public_names contains duplicate name {name}")]
    DuplicatePublicName { name: String },
    #[error("lifecycle operation does not match its root or target transition")]
    InvalidOperationRoot,
    #[error("lifecycle root is missing from its canonical state collection")]
    MissingRootState,
    #[error("lifecycle relation references a missing canonical identity")]
    MissingRelatedState,
    #[error("target transition does not match the canonical Logical Model state")]
    InvalidTargetTransition,
    #[error("target transition model kinds do not match")]
    TargetModelKindMismatch,
    #[error("target transition requested Model is deleted")]
    TargetModelDeleted,
    #[error("public_names must exactly match the affected Logical Model base names")]
    PublicNameMismatch,
    #[error("lifecycle operation/root does not match public_name_impact")]
    PublicNameImpactMismatch,
}

fn validate_operation_root(
    operation: LifecycleOperation,
    root: LifecycleRootKind,
    transition: Option<&LifecycleTargetTransition>,
) -> Result<(), LifecycleValidationError> {
    let valid = match operation {
        LifecycleOperation::QuickPublish => {
            root == LifecycleRootKind::Model && transition.is_none()
        }
        LifecycleOperation::TargetSwitch => {
            root == LifecycleRootKind::LogicalModel && transition.is_some()
        }
        LifecycleOperation::DeleteLogicalModel => {
            root == LifecycleRootKind::LogicalModel && transition.is_none()
        }
        LifecycleOperation::DeleteModel => root == LifecycleRootKind::Model && transition.is_none(),
        LifecycleOperation::DeleteProvider => {
            root == LifecycleRootKind::Provider && transition.is_none()
        }
    };
    if valid {
        Ok(())
    } else {
        Err(LifecycleValidationError::InvalidOperationRoot)
    }
}

fn validate_public_name_impact_alignment(
    operation: LifecycleOperation,
    root: &LifecycleRoot,
    impact: &LogicalPublicNameImpactV2,
) -> Result<(), LifecycleValidationError> {
    let (expected_operation, expected_root_kind) = match operation {
        LifecycleOperation::TargetSwitch => (
            LogicalPublicNameImpactOperation::TargetSwitch,
            LogicalPublicNameImpactRootKind::LogicalModel,
        ),
        LifecycleOperation::DeleteLogicalModel => (
            LogicalPublicNameImpactOperation::LogicalDelete,
            LogicalPublicNameImpactRootKind::LogicalModel,
        ),
        LifecycleOperation::DeleteModel => (
            LogicalPublicNameImpactOperation::ModelDelete,
            LogicalPublicNameImpactRootKind::Model,
        ),
        LifecycleOperation::DeleteProvider => (
            LogicalPublicNameImpactOperation::ProviderDelete,
            LogicalPublicNameImpactRootKind::Provider,
        ),
        LifecycleOperation::QuickPublish => {
            return Err(LifecycleValidationError::PublicNameImpactMismatch);
        }
    };
    let expected_lifecycle_root_kind = match expected_root_kind {
        LogicalPublicNameImpactRootKind::LogicalModel => LifecycleRootKind::LogicalModel,
        LogicalPublicNameImpactRootKind::Model => LifecycleRootKind::Model,
        LogicalPublicNameImpactRootKind::Provider => LifecycleRootKind::Provider,
        LogicalPublicNameImpactRootKind::PatchVariant => {
            return Err(LifecycleValidationError::PublicNameImpactMismatch);
        }
    };
    if impact.operation() == expected_operation
        && impact.root().kind == expected_root_kind
        && impact.root().id == root.id
        && root.kind == expected_lifecycle_root_kind
    {
        Ok(())
    } else {
        Err(LifecycleValidationError::PublicNameImpactMismatch)
    }
}

fn validate_provider_states(
    values: &[LifecycleProviderState],
) -> Result<(), LifecycleValidationError> {
    validate_unique_ids("providers", values.iter().map(|value| value.id))?;
    for value in values {
        validate_text("providers.provider_key", &value.provider_key)?;
        validate_text("providers.provider_name", &value.provider_name)?;
        validate_timestamp("providers.updated_at", value.updated_at, value.deleted_at)?;
    }
    Ok(())
}

fn validate_physical_model_states(
    values: &[LifecyclePhysicalModelState],
    providers: &[LifecycleProviderState],
) -> Result<(), LifecycleValidationError> {
    validate_unique_ids("physical_models", values.iter().map(|value| value.id))?;
    for value in values {
        validate_positive_id("physical_models.provider_id", value.provider_id)?;
        validate_text("physical_models.model_name", &value.model_name)?;
        validate_timestamp(
            "physical_models.updated_at",
            value.updated_at,
            value.deleted_at,
        )?;
        if !providers
            .iter()
            .any(|provider| provider.id == value.provider_id)
        {
            return Err(LifecycleValidationError::MissingRelatedState);
        }
    }
    Ok(())
}

fn validate_logical_model_states(
    values: &[LifecycleLogicalModelState],
    physical_models: &[LifecyclePhysicalModelState],
) -> Result<(), LifecycleValidationError> {
    validate_unique_ids("logical_models", values.iter().map(|value| value.id))?;
    for value in values {
        normalize_logical_model_name(value.name.clone()).map_err(|_| {
            LifecycleValidationError::EmptyText {
                field: "logical_models.name",
            }
        })?;
        validate_positive_id("logical_models.target_model_id", value.target_model_id)?;
        validate_non_negative("logical_models.revision", value.revision)?;
        validate_timestamp(
            "logical_models.updated_at",
            value.updated_at,
            value.deleted_at,
        )?;
        let Some(target) = physical_models
            .iter()
            .find(|model| model.id == value.target_model_id)
        else {
            return Err(LifecycleValidationError::MissingRelatedState);
        };
        if target.model_kind != value.model_kind {
            return Err(LifecycleValidationError::TargetModelKindMismatch);
        }
    }
    Ok(())
}

fn validate_api_key_states(
    values: &[LifecycleApiKeyState],
) -> Result<(), LifecycleValidationError> {
    validate_unique_ids("api_keys", values.iter().map(|value| value.id))?;
    for value in values {
        validate_text("api_keys.name", &value.name)?;
        validate_timestamp("api_keys.updated_at", value.updated_at, value.deleted_at)?;
    }
    Ok(())
}

fn validate_acl_states(
    values: &[LifecycleAclRuleState],
    api_keys: &[LifecycleApiKeyState],
    logical_models: &[LifecycleLogicalModelState],
) -> Result<(), LifecycleValidationError> {
    validate_unique_ids("acl_rules", values.iter().map(|value| value.id))?;
    for value in values {
        validate_positive_id("acl_rules.api_key_id", value.api_key_id)?;
        validate_positive_id("acl_rules.logical_model_id", value.logical_model_id)?;
        validate_timestamp("acl_rules.updated_at", value.updated_at, value.deleted_at)?;
        if !api_keys
            .iter()
            .any(|api_key| api_key.id == value.api_key_id)
            || !logical_models
                .iter()
                .any(|logical| logical.id == value.logical_model_id)
        {
            return Err(LifecycleValidationError::MissingRelatedState);
        }
    }
    Ok(())
}

fn validate_dependent_states(
    values: &[LifecycleDependentState],
) -> Result<(), LifecycleValidationError> {
    let mut previous = None;
    for value in values {
        validate_positive_id("dependents.id", value.id)?;
        validate_positive_id("dependents.owner_id", value.owner_id)?;
        if let Some(related_id) = value.related_id {
            validate_positive_id("dependents.related_id", related_id)?;
        }
        if let Some(revision) = value.revision {
            validate_non_negative("dependents.revision", revision)?;
        }
        validate_timestamp("dependents.updated_at", value.updated_at, value.deleted_at)?;
        let identity = (
            value.kind.canonical_order(),
            value.id,
            value.owner_id,
            value.related_id,
        );
        if previous == Some(identity) {
            return Err(LifecycleValidationError::DuplicateDependent);
        }
        previous = Some(identity);
    }
    Ok(())
}

fn validate_public_names(
    values: &[String],
    logical_models: &[LifecycleLogicalModelState],
) -> Result<(), LifecycleValidationError> {
    for pair in values.windows(2) {
        if pair[0] == pair[1] {
            return Err(LifecycleValidationError::DuplicatePublicName {
                name: pair[0].clone(),
            });
        }
    }
    for value in values {
        normalize_logical_model_name(value.clone()).map_err(|_| {
            LifecycleValidationError::EmptyText {
                field: "public_names",
            }
        })?;
    }
    let mut expected: Vec<_> = logical_models
        .iter()
        .filter(|logical| logical.deleted_at.is_none())
        .map(|logical| logical.name.clone())
        .collect();
    expected.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    expected.dedup();
    if values != expected {
        return Err(LifecycleValidationError::PublicNameMismatch);
    }
    Ok(())
}

fn validate_root_presence(
    root: &LifecycleRoot,
    providers: &[LifecycleProviderState],
    physical_models: &[LifecyclePhysicalModelState],
    logical_models: &[LifecycleLogicalModelState],
) -> Result<(), LifecycleValidationError> {
    let present = match root.kind {
        LifecycleRootKind::Provider => providers.iter().any(|value| value.id == root.id),
        LifecycleRootKind::Model => physical_models.iter().any(|value| value.id == root.id),
        LifecycleRootKind::LogicalModel => logical_models.iter().any(|value| value.id == root.id),
    };
    if present {
        Ok(())
    } else {
        Err(LifecycleValidationError::MissingRootState)
    }
}

fn validate_target_transition(
    root: &LifecycleRoot,
    transition: Option<&LifecycleTargetTransition>,
    logical_models: &[LifecycleLogicalModelState],
    physical_models: &[LifecyclePhysicalModelState],
) -> Result<(), LifecycleValidationError> {
    let Some(transition) = transition else {
        return Ok(());
    };
    validate_positive_id(
        "target_transition.logical_model_id",
        transition.logical_model_id,
    )?;
    validate_positive_id(
        "target_transition.current_target_model_id",
        transition.current_target_model_id,
    )?;
    validate_positive_id(
        "target_transition.requested_target_model_id",
        transition.requested_target_model_id,
    )?;
    validate_non_negative(
        "target_transition.expected_revision",
        transition.expected_revision,
    )?;
    let Some(logical) = logical_models
        .iter()
        .find(|value| value.id == transition.logical_model_id)
    else {
        return Err(LifecycleValidationError::InvalidTargetTransition);
    };
    if transition.logical_model_id != root.id
        || logical.target_model_id != transition.current_target_model_id
        || logical.revision != transition.expected_revision
    {
        return Err(LifecycleValidationError::InvalidTargetTransition);
    }
    let Some(requested) = physical_models
        .iter()
        .find(|value| value.id == transition.requested_target_model_id)
    else {
        return Err(LifecycleValidationError::MissingRelatedState);
    };
    if requested.deleted_at.is_some() {
        return Err(LifecycleValidationError::TargetModelDeleted);
    }
    if requested.model_kind != logical.model_kind {
        return Err(LifecycleValidationError::TargetModelKindMismatch);
    }
    Ok(())
}

fn validate_timestamp(
    field: &'static str,
    updated_at: i64,
    deleted_at: Option<i64>,
) -> Result<(), LifecycleValidationError> {
    validate_non_negative(field, updated_at)?;
    if let Some(deleted_at) = deleted_at {
        validate_non_negative("deleted_at", deleted_at)?;
    }
    Ok(())
}

fn validate_text(field: &'static str, value: &str) -> Result<(), LifecycleValidationError> {
    if value.is_empty() {
        Err(LifecycleValidationError::EmptyText { field })
    } else {
        Ok(())
    }
}

fn validate_positive_id(field: &'static str, value: i64) -> Result<(), LifecycleValidationError> {
    if value > 0 {
        Ok(())
    } else {
        Err(LifecycleValidationError::InvalidId { field })
    }
}

fn validate_non_negative(field: &'static str, value: i64) -> Result<(), LifecycleValidationError> {
    if value >= 0 {
        Ok(())
    } else {
        Err(LifecycleValidationError::InvalidNonNegative { field })
    }
}

fn validate_unique_ids(
    field: &'static str,
    values: impl Iterator<Item = i64>,
) -> Result<(), LifecycleValidationError> {
    let mut previous = None;
    for value in values {
        validate_positive_id(field, value)?;
        if previous == Some(value) {
            return Err(LifecycleValidationError::DuplicateId { field, id: value });
        }
        previous = Some(value);
    }
    Ok(())
}

fn sort_unique_ids(
    field: &'static str,
    values: &mut Vec<i64>,
) -> Result<(), LifecycleValidationError> {
    values.sort_unstable();
    validate_unique_ids(field, values.iter().copied())
}

fn decode_nibble(value: u8) -> Result<u8, LifecycleFingerprintError> {
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        _ => Err(LifecycleFingerprintError::InvalidHex),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        enums::BillingMode,
        logical_model::{
            LogicalPublicNameEntry, LogicalPublicNameFamily, LogicalPublicNameImpactInput,
            LogicalPublicNameImpactPrecondition, LogicalPublicNameImpactRoot,
            LogicalPublicNameRegistry,
        },
    };

    fn model(id: i64, provider_id: i64, kind: ModelKind) -> Model {
        Model {
            id,
            provider_id,
            current_version_id: id,
            revision: 0,
            model_name: format!("physical-{id}"),
            real_model_name: None,
            model_kind: kind,
            billing_mode: BillingMode::Free,
            deleted_at: None,
            is_enabled: false,
            is_direct_access_enabled: true,
            created_at: 10,
            updated_at: 11,
        }
    }

    fn logical(id: i64, target: &Model, name: &str, revision: i64) -> LogicalModel {
        LogicalModel {
            id,
            name: name.to_string(),
            description: Some("not included in lifecycle projection".to_string()),
            model_kind: target.model_kind.clone(),
            target_model_id: target.id,
            is_enabled: true,
            revision,
            deleted_at: None,
            created_at: 20,
            updated_at: 21,
        }
    }

    fn projection(reverse: bool) -> LifecycleStateProjectionV1 {
        let mut providers = vec![
            LifecycleProviderState {
                id: 2,
                provider_key: "provider-b".to_string(),
                provider_name: "Provider B".to_string(),
                is_enabled: true,
                updated_at: 102,
                deleted_at: None,
            },
            LifecycleProviderState {
                id: 1,
                provider_key: "provider-a".to_string(),
                provider_name: "Provider A".to_string(),
                is_enabled: true,
                updated_at: 101,
                deleted_at: None,
            },
        ];
        let mut physical_models = vec![
            LifecyclePhysicalModelState {
                id: 20,
                provider_id: 2,
                model_name: "new-model".to_string(),
                model_kind: ModelKind::Chat,
                is_enabled: false,
                is_direct_access_enabled: false,
                updated_at: 202,
                deleted_at: None,
            },
            LifecyclePhysicalModelState {
                id: 10,
                provider_id: 1,
                model_name: "old-model".to_string(),
                model_kind: ModelKind::Chat,
                is_enabled: true,
                is_direct_access_enabled: true,
                updated_at: 201,
                deleted_at: None,
            },
        ];
        let mut api_keys = vec![
            LifecycleApiKeyState {
                id: 200,
                name: "second key".to_string(),
                is_enabled: false,
                updated_at: 402,
                deleted_at: None,
            },
            LifecycleApiKeyState {
                id: 100,
                name: "first key".to_string(),
                is_enabled: true,
                updated_at: 401,
                deleted_at: None,
            },
        ];
        let mut acl_rules = vec![
            LifecycleAclRuleState {
                id: 2000,
                api_key_id: 200,
                logical_model_id: 30,
                is_enabled: false,
                updated_at: 502,
                deleted_at: None,
            },
            LifecycleAclRuleState {
                id: 1000,
                api_key_id: 100,
                logical_model_id: 30,
                is_enabled: true,
                updated_at: 501,
                deleted_at: None,
            },
        ];
        let mut dependents = vec![
            LifecycleDependentState {
                kind: LifecycleDependentKind::RequestPatchRule,
                id: 700,
                owner_id: 600,
                related_id: Some(20),
                revision: Some(3),
                is_enabled: Some(true),
                updated_at: 602,
                deleted_at: None,
            },
            LifecycleDependentState {
                kind: LifecycleDependentKind::ModelRateCardReference,
                id: 800,
                owner_id: 20,
                related_id: Some(900),
                revision: None,
                is_enabled: None,
                updated_at: 601,
                deleted_at: None,
            },
        ];
        if reverse {
            providers.reverse();
            physical_models.reverse();
            api_keys.reverse();
            acl_rules.reverse();
            dependents.reverse();
        }
        LifecycleStateProjectionV1::try_new(LifecycleStateProjectionInput {
            operation: LifecycleOperation::TargetSwitch,
            root: LifecycleRoot {
                kind: LifecycleRootKind::LogicalModel,
                id: 30,
            },
            target_transition: Some(LifecycleTargetTransition {
                logical_model_id: 30,
                current_target_model_id: 10,
                requested_target_model_id: 20,
                expected_revision: 4,
            }),
            providers,
            physical_models,
            logical_models: vec![LifecycleLogicalModelState {
                id: 30,
                name: "public-chat".to_string(),
                model_kind: ModelKind::Chat,
                target_model_id: 10,
                is_enabled: true,
                revision: 4,
                updated_at: 301,
                deleted_at: None,
            }],
            api_keys,
            acl_rules,
            dependents,
            public_names: vec!["public-chat".to_string()],
        })
        .unwrap()
    }

    fn public_name_impact() -> LogicalPublicNameImpactV2 {
        let entries = vec![LogicalPublicNameEntry {
            public_name: "public-chat".to_string(),
            logical_model_id: 30,
            base_name: "public-chat".to_string(),
            suffix: None,
            provenance: Vec::new(),
        }];
        let registry = LogicalPublicNameRegistry {
            families: vec![LogicalPublicNameFamily {
                logical_model_id: 30,
                base_name: "public-chat".to_string(),
                provider_id: Some(1),
                declared_request_contracts: Vec::new(),
                entries: entries.clone(),
            }],
            entries,
            diagnostics: Vec::new(),
        };
        let mut after = registry.clone();
        after.families[0].provider_id = Some(2);
        LogicalPublicNameImpactV2::try_new(LogicalPublicNameImpactInput {
            operation: LogicalPublicNameImpactOperation::TargetSwitch,
            root: LogicalPublicNameImpactRoot {
                kind: LogicalPublicNameImpactRootKind::LogicalModel,
                id: 30,
                affected_logical_model_ids: vec![30],
                affected_provider_ids: Vec::new(),
                affected_variant_ids: Vec::new(),
            },
            preconditions: vec![LogicalPublicNameImpactPrecondition::LogicalModel {
                id: 30,
                name: "public-chat".to_string(),
                target_model_id: 10,
                revision: 4,
                updated_at: 301,
                deleted: false,
            }],
            before: registry.clone(),
            after,
        })
        .unwrap()
    }

    fn projection_v3(reverse: bool) -> LifecycleStateProjectionV3 {
        let value = projection(reverse);
        LifecycleStateProjectionV3::try_new(LifecycleStateProjectionV3Input {
            operation: value.operation,
            root: value.root,
            target_transition: value.target_transition,
            providers: value.providers,
            physical_models: value.physical_models,
            logical_models: value.logical_models,
            api_keys: value.api_keys,
            acl_rules: value.acl_rules,
            dependents: value.dependents,
            public_name_impact: public_name_impact(),
        })
        .unwrap()
    }

    #[test]
    fn canonical_fingerprint_is_golden_stable_and_order_independent() {
        let ordered = projection(false);
        let reordered = projection(true);
        let fingerprint = ordered.fingerprint().unwrap();
        assert_eq!(fingerprint, reordered.fingerprint().unwrap());
        assert_eq!(
            fingerprint.as_hex(),
            "072e07940727f0575e551d93bf92037033a229a6868c5197c5b1ef17363b8c35"
        );
        assert!(matches!(
            LifecycleStateFingerprint::parse_for_contract(1, &fingerprint.as_hex()),
            Err(LifecycleFingerprintError::UnsupportedContractVersion { actual: 1 })
        ));
        assert_eq!(
            LifecycleStateFingerprint::parse_for_contract(3, &fingerprint.as_hex()).unwrap(),
            fingerprint
        );
        assert_eq!(fingerprint.as_hex().len(), 64);
    }

    #[test]
    fn every_bound_state_family_changes_the_fingerprint() {
        let baseline = projection(false).fingerprint().unwrap();
        let assert_changed = |mutate: fn(&mut LifecycleStateProjectionInput)| {
            let value = projection_input();
            let mut value = value;
            mutate(&mut value);
            assert_ne!(
                baseline,
                LifecycleStateProjectionV1::try_new(value)
                    .unwrap()
                    .fingerprint()
                    .unwrap()
            );
        };
        assert_changed(|value| value.providers[0].updated_at += 1);
        assert_changed(|value| value.physical_models[0].is_direct_access_enabled = false);
        assert_changed(|value| {
            value.logical_models[0].revision += 1;
            value.target_transition.as_mut().unwrap().expected_revision += 1;
        });
        assert_changed(|value| value.api_keys[0].is_enabled = false);
        assert_changed(|value| value.acl_rules[0].is_enabled = false);
        assert_changed(|value| value.dependents[0].revision = Some(4));
        assert_changed(|value| {
            value
                .target_transition
                .as_mut()
                .unwrap()
                .requested_target_model_id = 10
        });
    }

    fn projection_input() -> LifecycleStateProjectionInput {
        let value = projection(false);
        LifecycleStateProjectionInput {
            operation: value.operation,
            root: value.root,
            target_transition: value.target_transition,
            providers: value.providers,
            physical_models: value.physical_models,
            logical_models: value.logical_models,
            api_keys: value.api_keys,
            acl_rules: value.acl_rules,
            dependents: value.dependents,
            public_names: value.public_names,
        }
    }

    #[test]
    fn duplicate_identity_invalid_relationship_and_bad_fingerprint_are_rejected() {
        let mut duplicate = projection_input();
        duplicate.acl_rules.push(duplicate.acl_rules[0].clone());
        assert!(matches!(
            LifecycleStateProjectionV1::try_new(duplicate),
            Err(LifecycleValidationError::DuplicateId {
                field: "acl_rules",
                ..
            })
        ));

        let mut missing = projection_input();
        missing.api_keys.clear();
        assert_eq!(
            LifecycleStateProjectionV1::try_new(missing),
            Err(LifecycleValidationError::MissingRelatedState)
        );

        for value in [
            "abc",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
        ] {
            assert!(matches!(
                LifecycleStateFingerprint::parse_hex(value),
                Err(LifecycleFingerprintError::InvalidHex)
            ));
        }
        assert!(matches!(
            LifecycleStateFingerprint::parse_for_contract(
                1,
                "0000000000000000000000000000000000000000000000000000000000000000"
            ),
            Err(LifecycleFingerprintError::UnsupportedContractVersion { actual: 1 })
        ));
    }

    #[test]
    fn channel_public_name_lifecycle_v3_is_canonical_and_rejects_retired_contracts() {
        let ordered = projection_v3(false);
        let reordered = projection_v3(true);
        let fingerprint = ordered.fingerprint().unwrap();
        assert_eq!(ordered.contract_version(), 3);
        assert_eq!(fingerprint, reordered.fingerprint().unwrap());
        assert_eq!(
            fingerprint.as_hex(),
            "16896a559ba04469e0c39f0f5ae2d99e78579a2d077176804ad7dd660caaaa95"
        );
        let encoded = serde_json::to_vec(&ordered).unwrap();
        assert!(encoded.starts_with(b"{\"contract_version\":3,"));
        assert_eq!(
            encoded,
            include_str!("fixtures/channel_lifecycle_v3.json")
                .trim_end()
                .as_bytes()
        );
        assert!(matches!(
            LifecycleStateFingerprint::parse_for_contract(2, &fingerprint.as_hex()),
            Err(LifecycleFingerprintError::UnsupportedContractVersion { actual: 2 })
        ));
        assert_eq!(
            ordered.public_name_impact().operation(),
            LogicalPublicNameImpactOperation::TargetSwitch
        );
        assert!(matches!(
            LifecycleStateFingerprint::parse_for_contract(1, &fingerprint.as_hex()),
            Err(LifecycleFingerprintError::UnsupportedContractVersion { actual: 1 })
        ));
        assert_eq!(
            LifecycleStateFingerprint::parse_for_contract(3, &fingerprint.as_hex()).unwrap(),
            fingerprint
        );
    }

    #[test]
    fn r53_public_name_lifecycle_v2_rejects_misaligned_impact() {
        let value = projection(false);
        let mut impact_input = LogicalPublicNameImpactInput {
            operation: LogicalPublicNameImpactOperation::LogicalDelete,
            root: LogicalPublicNameImpactRoot {
                kind: LogicalPublicNameImpactRootKind::LogicalModel,
                id: 30,
                affected_logical_model_ids: vec![30],
                affected_provider_ids: Vec::new(),
                affected_variant_ids: Vec::new(),
            },
            preconditions: Vec::new(),
            before: LogicalPublicNameRegistry::default(),
            after: LogicalPublicNameRegistry::default(),
        };
        let impact = LogicalPublicNameImpactV2::try_new(impact_input.clone()).unwrap();
        assert_eq!(
            LifecycleStateProjectionV3::try_new(LifecycleStateProjectionV3Input {
                operation: value.operation,
                root: value.root,
                target_transition: value.target_transition,
                providers: value.providers,
                physical_models: value.physical_models,
                logical_models: value.logical_models,
                api_keys: value.api_keys,
                acl_rules: value.acl_rules,
                dependents: value.dependents,
                public_name_impact: impact,
            }),
            Err(LifecycleValidationError::PublicNameImpactMismatch)
        );

        impact_input.operation = LogicalPublicNameImpactOperation::TargetSwitch;
        assert!(LogicalPublicNameImpactV2::try_new(impact_input).is_ok());
    }

    #[test]
    fn version_is_the_first_canonical_field_and_changes_the_hash() {
        let value = projection(false);
        let encoded = serde_json::to_vec(&value).unwrap();
        assert!(encoded.starts_with(b"{\"contract_version\":1,"));
        let changed_version = String::from_utf8(encoded).unwrap().replacen(
            "\"contract_version\":1",
            "\"contract_version\":2",
            1,
        );
        let changed_hash = LifecycleStateFingerprint::from_bytes(
            Sha256::digest(changed_version.as_bytes()).into(),
        );
        assert_ne!(value.fingerprint().unwrap(), changed_hash);
    }

    #[test]
    fn quick_publish_classifies_create_noop_and_same_kind_switch() {
        let target_a = model(10, 1, ModelKind::Chat);
        let target_b = model(20, 2, ModelKind::Chat);
        assert!(matches!(
            plan_quick_publish(Some("public-chat".to_string()), &target_a, None).unwrap(),
            QuickPublishPlan::Create {
                name,
                target_model_id: 10,
                model_kind: ModelKind::Chat,
            } if name == "public-chat"
        ));
        let existing = logical(30, &target_a, "public-chat", 4);
        assert_eq!(
            plan_quick_publish(Some("public-chat".to_string()), &target_a, Some(&existing))
                .unwrap(),
            QuickPublishPlan::Unchanged {
                logical_model_id: 30,
                revision: 4,
            }
        );
        assert_eq!(
            plan_quick_publish(Some("public-chat".to_string()), &target_b, Some(&existing))
                .unwrap(),
            QuickPublishPlan::SwitchRequiresConfirmation {
                logical_model_id: 30,
                current_target_model_id: 10,
                requested_target_model_id: 20,
                expected_revision: 4,
            }
        );
    }

    #[test]
    fn quick_publish_and_switch_reject_invalid_default_deleted_and_kind_drift() {
        let invalid_name = Model {
            model_name: "owner/physical".to_string(),
            ..model(10, 1, ModelKind::Chat)
        };
        assert!(matches!(
            plan_quick_publish(None, &invalid_name, None),
            Err(LogicalModelValidationError::InvalidNameCharacter)
        ));

        let mut deleted = model(10, 1, ModelKind::Chat);
        deleted.deleted_at = Some(12);
        assert_eq!(
            plan_quick_publish(Some("public-chat".to_string()), &deleted, None),
            Err(LogicalModelValidationError::TargetModelDeleted)
        );

        let target = model(10, 1, ModelKind::Chat);
        let existing = logical(30, &target, "public-chat", 4);
        let embedding = model(20, 2, ModelKind::Embedding);
        assert_eq!(
            plan_quick_publish(Some("public-chat".to_string()), &embedding, Some(&existing)),
            Err(LogicalModelValidationError::TargetModelKindMismatch)
        );
    }

    #[test]
    fn target_switch_checks_revision_before_noop_and_increments_only_real_change() {
        let current = model(10, 1, ModelKind::Chat);
        let logical = logical(30, &current, "public-chat", 4);
        assert_eq!(
            logical.plan_target_switch(&current, 3),
            Err(LogicalModelValidationError::RevisionConflict {
                expected: 3,
                actual: 4,
            })
        );
        assert_eq!(
            logical.plan_target_switch(&current, 4).unwrap(),
            LogicalModelTargetSwitchPlan::Unchanged
        );
        assert_eq!(
            logical
                .plan_target_switch(&model(20, 2, ModelKind::Chat), 4)
                .unwrap(),
            LogicalModelTargetSwitchPlan::Changed {
                target_model_id: 20,
                next_revision: 5,
            }
        );
    }

    #[test]
    fn impact_counts_and_receipt_are_canonical_without_description_or_secret() {
        let value = projection(false);
        assert_eq!(value.acl_rule_count(), 2);
        assert_eq!(value.enabled_acl_rule_count(), 1);
        assert_eq!(value.affected_api_key_count(), 2);
        assert!(value.requires_expanded_confirmation());
        let json = serde_json::to_string(&value).unwrap();
        assert!(!json.contains("description"));
        assert!(!json.contains("secret"));

        let receipt = LifecycleApplyReceipt::try_new(LifecycleApplyReceipt {
            operation: LifecycleOperation::TargetSwitch,
            root: LifecycleRoot {
                kind: LifecycleRootKind::LogicalModel,
                id: 30,
            },
            affected_provider_ids: vec![2, 1],
            affected_model_ids: vec![20, 10],
            affected_logical_model_ids: vec![30],
            affected_acl_rule_ids: vec![2000, 1000],
            affected_api_key_ids: vec![200, 100],
            resulting_logical_revision: Some(5),
            committed_at: 900,
        })
        .unwrap();
        assert_eq!(receipt.affected_provider_ids, vec![1, 2]);
        assert_eq!(receipt.affected_acl_rule_ids, vec![1000, 2000]);
    }
}
