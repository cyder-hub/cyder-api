use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use crate::enums::{BillingMode, RequestOperation};

use super::{ModelValueError, normalize_initial_upstream_name};

pub const MAX_MODEL_CAPABILITIES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelCapability {
    Conversation,
    ImageGeneration,
    ImageEdit,
    Embedding,
    Rerank,
    CountTokens,
    ConversationImageOutput,
    HostedImageTool,
}

impl ModelCapability {
    pub const ALL: [Self; 8] = [
        Self::Conversation,
        Self::ImageGeneration,
        Self::ImageEdit,
        Self::Embedding,
        Self::Rerank,
        Self::CountTokens,
        Self::ConversationImageOutput,
        Self::HostedImageTool,
    ];

    pub const fn for_operation(operation: RequestOperation) -> Option<Self> {
        match operation {
            RequestOperation::Conversation => Some(Self::Conversation),
            RequestOperation::ImageGeneration => Some(Self::ImageGeneration),
            RequestOperation::ImageEdit => Some(Self::ImageEdit),
            RequestOperation::Embedding => Some(Self::Embedding),
            RequestOperation::Rerank => Some(Self::Rerank),
            RequestOperation::CountTokens => Some(Self::CountTokens),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ModelCapabilitySet(BTreeSet<ModelCapability>);

impl<'de> Deserialize<'de> for ModelCapabilitySet {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let values = Vec::<ModelCapability>::deserialize(deserializer)?;
        Self::try_from_vec(values).map_err(de::Error::custom)
    }
}

impl ModelCapabilitySet {
    pub fn try_from_vec(values: Vec<ModelCapability>) -> Result<Self, CapabilityContractError> {
        if values.len() > MAX_MODEL_CAPABILITIES {
            return Err(CapabilityContractError::TooManyCapabilities);
        }
        let original_len = values.len();
        let values = values.into_iter().collect::<BTreeSet<_>>();
        if values.len() != original_len {
            return Err(CapabilityContractError::DuplicateCapability);
        }
        Ok(Self(values))
    }

    pub fn from_array<const N: usize>(values: [ModelCapability; N]) -> Self {
        Self::try_from_vec(values.into()).expect("static capability set must be valid")
    }

    pub fn contains(&self, capability: ModelCapability) -> bool {
        self.0.contains(&capability)
    }

    pub fn iter(&self) -> impl Iterator<Item = ModelCapability> + '_ {
        self.0.iter().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn billing_scenes(&self) -> impl Iterator<Item = BillingScene> + '_ {
        BillingScene::ALL
            .into_iter()
            .filter(|scene| self.contains(scene.required_capability()))
    }

    pub fn intersection(&self, declared: &Self) -> Self {
        Self(self.0.intersection(&declared.0).copied().collect())
    }

    fn without_invalid_dependencies(mut self) -> Self {
        if !self.contains(ModelCapability::Conversation) {
            self.0.remove(&ModelCapability::ConversationImageOutput);
        }
        self
    }

    pub fn validate_physical(&self) -> Result<(), CapabilityContractError> {
        if self.contains(ModelCapability::ConversationImageOutput)
            && !self.contains(ModelCapability::Conversation)
        {
            return Err(CapabilityContractError::MissingConversationDependency);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CapabilityContractError {
    #[error("model capability set exceeds its closed bound")]
    TooManyCapabilities,
    #[error("model capability set contains a duplicate")]
    DuplicateCapability,
    #[error("CONVERSATION_IMAGE_OUTPUT requires CONVERSATION")]
    MissingConversationDependency,
    #[error("model execution aggregate ownership is invalid")]
    InvalidOwnership,
    #[error("model execution value is invalid")]
    InvalidValue,
    #[error("wallet deduction requires a bound Rate Card")]
    WalletRequiresRateCard,
    #[error("model execution revision conflict")]
    RevisionConflict,
    #[error("model execution revision or version overflow")]
    Overflow,
    #[error("default image tool model must belong to the same Provider")]
    InvalidDefaultToolOwner,
    #[error("current model dependency prevents deletion")]
    CurrentDependency,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillingScene {
    Conversation,
    ImageGeneration,
    ImageEdit,
    Embedding,
    Rerank,
    CountTokens,
    HostedImageTool,
}

impl BillingScene {
    pub const ALL: [Self; 7] = [
        Self::Conversation,
        Self::ImageGeneration,
        Self::ImageEdit,
        Self::Embedding,
        Self::Rerank,
        Self::CountTokens,
        Self::HostedImageTool,
    ];

    pub const fn for_operation(operation: RequestOperation) -> Option<Self> {
        match operation {
            RequestOperation::Conversation => Some(Self::Conversation),
            RequestOperation::ImageGeneration => Some(Self::ImageGeneration),
            RequestOperation::ImageEdit => Some(Self::ImageEdit),
            RequestOperation::Embedding => Some(Self::Embedding),
            RequestOperation::Rerank => Some(Self::Rerank),
            RequestOperation::CountTokens => Some(Self::CountTokens),
        }
    }

    pub const fn required_capability(self) -> ModelCapability {
        match self {
            Self::Conversation => ModelCapability::Conversation,
            Self::ImageGeneration => ModelCapability::ImageGeneration,
            Self::ImageEdit => ModelCapability::ImageEdit,
            Self::Embedding => ModelCapability::Embedding,
            Self::Rerank => ModelCapability::Rerank,
            Self::CountTokens => ModelCapability::CountTokens,
            Self::HostedImageTool => ModelCapability::HostedImageTool,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    content = "capabilities",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub enum LogicalCapabilityPolicy {
    FollowTarget,
    AllowOnly(ModelCapabilitySet),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalCapabilityEvaluation {
    pub target_capabilities: ModelCapabilitySet,
    pub declared_capabilities: Option<ModelCapabilitySet>,
    pub effective_capabilities: ModelCapabilitySet,
}

impl LogicalCapabilityEvaluation {
    pub fn supports_operation(&self, operation: RequestOperation) -> bool {
        ModelCapability::for_operation(operation)
            .is_some_and(|capability| self.effective_capabilities.contains(capability))
    }
}

pub fn evaluate_logical_capabilities(
    target: &ModelCapabilitySet,
    policy: &LogicalCapabilityPolicy,
) -> LogicalCapabilityEvaluation {
    let (declared_capabilities, effective_capabilities) = match policy {
        LogicalCapabilityPolicy::FollowTarget => (None, target.clone()),
        LogicalCapabilityPolicy::AllowOnly(declared) => (
            Some(declared.clone()),
            target.intersection(declared).without_invalid_dependencies(),
        ),
    };
    LogicalCapabilityEvaluation {
        target_capabilities: target.clone(),
        declared_capabilities,
        effective_capabilities,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityModelRoot {
    pub id: i64,
    pub provider_id: i64,
    pub current_version_id: i64,
    pub current_public_name: String,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityModelVersion {
    pub id: i64,
    pub model_id: i64,
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub capabilities: ModelCapabilitySet,
    pub default_image_tool_model_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedCapabilityModel {
    pub root: CapabilityModelRoot,
    pub current: CapabilityModelVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityModelDraft {
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub capabilities: ModelCapabilitySet,
    pub default_image_tool_model_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilityModelMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: CapabilityModelVersion,
    },
}

impl CapabilityModelVersion {
    pub fn validate_content(&self) -> Result<(), CapabilityContractError> {
        if self.id <= 0
            || self.model_id <= 0
            || self.provider_id <= 0
            || self.created_at < 0
            || self.default_image_tool_model_id.is_some_and(|id| id <= 0)
        {
            return Err(CapabilityContractError::InvalidValue);
        }
        normalize_initial_upstream_name(&self.public_name, Some(&self.upstream_model_name))
            .map_err(map_model_value_error)?;
        self.capabilities.validate_physical()
    }
}

impl VersionedCapabilityModel {
    pub fn validate(&self) -> Result<(), CapabilityContractError> {
        if self.root.id <= 0
            || self.root.provider_id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.model_id != self.root.id
            || self.current.provider_id != self.root.provider_id
            || self.root.current_public_name != self.current.public_name
            || self.root.revision < 0
            || self.root.created_at < 0
            || self.root.updated_at < self.root.created_at
        {
            return Err(CapabilityContractError::InvalidOwnership);
        }
        self.current.validate_content()
    }

    pub fn supports_operation(&self, operation: RequestOperation) -> bool {
        self.current.is_enabled
            && ModelCapability::for_operation(operation)
                .is_some_and(|capability| self.current.capabilities.contains(capability))
    }

    pub fn can_execute_direct(&self, operation: RequestOperation) -> bool {
        self.current.direct_access_enabled && self.supports_operation(operation)
    }

    pub fn can_participate_as_hosted_image_tool(&self) -> bool {
        self.current.is_enabled
            && self
                .current
                .capabilities
                .contains(ModelCapability::HostedImageTool)
    }

    pub fn validate_default_image_tool_reference(
        &self,
        referenced: Option<&Self>,
    ) -> Result<(), CapabilityContractError> {
        match self.current.default_image_tool_model_id {
            None => Ok(()),
            Some(id) => {
                let referenced =
                    referenced.ok_or(CapabilityContractError::InvalidDefaultToolOwner)?;
                if referenced.root.id != id
                    || referenced.root.provider_id != self.root.provider_id
                    || referenced.root.deleted_at.is_some()
                {
                    Err(CapabilityContractError::InvalidDefaultToolOwner)
                } else {
                    Ok(())
                }
            }
        }
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        mut draft: CapabilityModelDraft,
    ) -> Result<CapabilityModelMutationPlan, CapabilityContractError> {
        self.validate()?;
        if expected_revision != self.root.revision {
            return Err(CapabilityContractError::RevisionConflict);
        }
        if new_version_id <= 0 || now < self.current.created_at {
            return Err(CapabilityContractError::InvalidValue);
        }
        draft.public_name = draft.public_name.trim().to_string();
        draft.upstream_model_name = draft.upstream_model_name.trim().to_string();
        normalize_initial_upstream_name(&draft.public_name, Some(&draft.upstream_model_name))
            .map_err(map_model_value_error)?;
        draft.capabilities.validate_physical()?;
        if draft.default_image_tool_model_id.is_some_and(|id| id <= 0) {
            return Err(CapabilityContractError::InvalidValue);
        }
        if draft.public_name == self.current.public_name
            && draft.upstream_model_name == self.current.upstream_model_name
            && draft.is_enabled == self.current.is_enabled
            && draft.direct_access_enabled == self.current.direct_access_enabled
            && draft.capabilities == self.current.capabilities
            && draft.default_image_tool_model_id == self.current.default_image_tool_model_id
        {
            return Ok(CapabilityModelMutationPlan::Noop);
        }
        let version = CapabilityModelVersion {
            id: new_version_id,
            model_id: self.root.id,
            provider_id: self.root.provider_id,
            public_name: draft.public_name,
            upstream_model_name: draft.upstream_model_name,
            is_enabled: draft.is_enabled,
            direct_access_enabled: draft.direct_access_enabled,
            capabilities: draft.capabilities,
            default_image_tool_model_id: draft.default_image_tool_model_id,
            created_at: now,
        };
        Ok(CapabilityModelMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(CapabilityContractError::Overflow)?,
            version,
        })
    }

    pub fn validate_plan(
        &self,
        plan: &CapabilityModelMutationPlan,
        now: i64,
    ) -> Result<(), CapabilityContractError> {
        let CapabilityModelMutationPlan::AppendVersion {
            expected_revision,
            version,
            ..
        } = plan
        else {
            return self.validate();
        };
        if version.model_id != self.root.id
            || version.provider_id != self.root.provider_id
            || version.id == self.current.id
        {
            return Err(CapabilityContractError::InvalidOwnership);
        }
        let expected = self.plan_update(
            *expected_revision,
            version.id,
            now,
            CapabilityModelDraft {
                public_name: version.public_name.clone(),
                upstream_model_name: version.upstream_model_name.clone(),
                is_enabled: version.is_enabled,
                direct_access_enabled: version.direct_access_enabled,
                capabilities: version.capabilities.clone(),
                default_image_tool_model_id: version.default_image_tool_model_id,
            },
        )?;
        if &expected == plan {
            Ok(())
        } else {
            Err(CapabilityContractError::InvalidValue)
        }
    }
}

fn map_model_value_error(error: ModelValueError) -> CapabilityContractError {
    match error {
        ModelValueError::InvalidName => CapabilityContractError::InvalidValue,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityModelDependencies {
    pub logical_model_ids: BTreeSet<i64>,
    pub patch_variant_ids: BTreeSet<i64>,
    pub api_key_version_ids: BTreeSet<i64>,
    pub default_image_tool_referrer_model_ids: BTreeSet<i64>,
}

impl CapabilityModelDependencies {
    pub fn validate_delete(&self) -> Result<(), CapabilityContractError> {
        if self.logical_model_ids.is_empty()
            && self.patch_variant_ids.is_empty()
            && self.api_key_version_ids.is_empty()
            && self.default_image_tool_referrer_model_ids.is_empty()
        {
            Ok(())
        } else {
            Err(CapabilityContractError::CurrentDependency)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelBillingProfileRoot {
    pub id: i64,
    pub model_id: i64,
    pub scene: BillingScene,
    pub current_version_id: i64,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelBillingProfileVersion {
    pub id: i64,
    pub profile_id: i64,
    pub model_id: i64,
    pub version_no: i64,
    pub mode: BillingMode,
    pub rate_card_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedModelBillingProfile {
    pub root: ModelBillingProfileRoot,
    pub current: ModelBillingProfileVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelBillingProfileDraft {
    pub mode: BillingMode,
    pub rate_card_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelBillingProfileMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: ModelBillingProfileVersion,
    },
}

impl VersionedModelBillingProfile {
    pub fn validate(&self) -> Result<(), CapabilityContractError> {
        if self.root.id <= 0
            || self.root.model_id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.profile_id != self.root.id
            || self.current.model_id != self.root.model_id
            || self.current.version_no <= 0
            || self.root.revision < 0
            || self.root.created_at < 0
            || self.root.updated_at < self.root.created_at
            || self.current.created_at < self.root.created_at
            || self.current.rate_card_id.is_some_and(|id| id <= 0)
        {
            Err(CapabilityContractError::InvalidOwnership)
        } else {
            Ok(())
        }
    }

    pub fn is_dispatch_ready(&self) -> bool {
        self.current.mode == BillingMode::Free || self.current.rate_card_id.is_some()
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ModelBillingProfileDraft,
    ) -> Result<ModelBillingProfileMutationPlan, CapabilityContractError> {
        self.validate()?;
        if expected_revision != self.root.revision {
            return Err(CapabilityContractError::RevisionConflict);
        }
        if new_version_id <= 0
            || now < self.current.created_at
            || draft.rate_card_id.is_some_and(|id| id <= 0)
        {
            return Err(CapabilityContractError::InvalidValue);
        }
        if draft.mode == self.current.mode && draft.rate_card_id == self.current.rate_card_id {
            return Ok(ModelBillingProfileMutationPlan::Noop);
        }
        Ok(ModelBillingProfileMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(CapabilityContractError::Overflow)?,
            version: ModelBillingProfileVersion {
                id: new_version_id,
                profile_id: self.root.id,
                model_id: self.root.model_id,
                version_no: self
                    .current
                    .version_no
                    .checked_add(1)
                    .ok_or(CapabilityContractError::Overflow)?,
                mode: draft.mode,
                rate_card_id: draft.rate_card_id,
                created_at: now,
            },
        })
    }

    pub fn validate_plan(
        &self,
        plan: &ModelBillingProfileMutationPlan,
        now: i64,
    ) -> Result<(), CapabilityContractError> {
        let ModelBillingProfileMutationPlan::AppendVersion {
            expected_revision,
            version,
            ..
        } = plan
        else {
            return self.validate();
        };
        if version.profile_id != self.root.id
            || version.model_id != self.root.model_id
            || version.id == self.current.id
        {
            return Err(CapabilityContractError::InvalidOwnership);
        }
        let expected = self.plan_update(
            *expected_revision,
            version.id,
            now,
            ModelBillingProfileDraft {
                mode: version.mode,
                rate_card_id: version.rate_card_id,
            },
        )?;
        if &expected == plan {
            Ok(())
        } else {
            Err(CapabilityContractError::InvalidValue)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities(values: &[ModelCapability]) -> ModelCapabilitySet {
        ModelCapabilitySet::try_from_vec(values.to_vec()).unwrap()
    }

    fn model(id: i64, provider_id: i64, values: &[ModelCapability]) -> VersionedCapabilityModel {
        VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id,
                provider_id,
                current_version_id: id + 100,
                current_public_name: format!("model-{id}"),
                revision: 3,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: CapabilityModelVersion {
                id: id + 100,
                model_id: id,
                provider_id,
                public_name: format!("model-{id}"),
                upstream_model_name: format!("upstream-{id}"),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: capabilities(values),
                default_image_tool_model_id: None,
                created_at: 1,
            },
        }
    }

    #[test]
    fn physical_dependencies_and_hosted_tool_independence_are_closed() {
        assert!(matches!(
            capabilities(&[ModelCapability::ConversationImageOutput]).validate_physical(),
            Err(CapabilityContractError::MissingConversationDependency)
        ));
        let hosted = model(1, 7, &[ModelCapability::HostedImageTool]);
        assert!(hosted.validate().is_ok());
        assert!(hosted.can_participate_as_hosted_image_tool());
        assert!(!hosted.supports_operation(RequestOperation::ImageGeneration));
        assert!(!hosted.supports_operation(RequestOperation::Conversation));
    }

    #[test]
    fn follow_target_and_explicit_empty_allow_only_remain_distinct() {
        let target = capabilities(&[
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]);
        let followed =
            evaluate_logical_capabilities(&target, &LogicalCapabilityPolicy::FollowTarget);
        assert_eq!(followed.declared_capabilities, None);
        assert!(followed.supports_operation(RequestOperation::Conversation));

        let empty = ModelCapabilitySet::default();
        let denied = evaluate_logical_capabilities(
            &target,
            &LogicalCapabilityPolicy::AllowOnly(empty.clone()),
        );
        assert_eq!(denied.declared_capabilities, Some(empty));
        assert!(denied.effective_capabilities.is_empty());
    }

    #[test]
    fn allow_only_accepts_non_subset_and_filters_orphaned_child_capabilities() {
        let declared = capabilities(&[
            ModelCapability::ImageEdit,
            ModelCapability::ConversationImageOutput,
        ]);
        let first_target = capabilities(&[
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]);
        let first = evaluate_logical_capabilities(
            &first_target,
            &LogicalCapabilityPolicy::AllowOnly(declared.clone()),
        );
        assert!(first.effective_capabilities.is_empty());
        assert_eq!(first.declared_capabilities, Some(declared.clone()));

        let second_target = capabilities(&[ModelCapability::ImageEdit]);
        let second = evaluate_logical_capabilities(
            &second_target,
            &LogicalCapabilityPolicy::AllowOnly(declared.clone()),
        );
        assert!(second.supports_operation(RequestOperation::ImageEdit));
        assert_eq!(second.declared_capabilities, Some(declared));
    }

    #[test]
    fn execution_changes_append_frozen_versions_and_reject_owner_forgery() {
        let current = model(3, 7, &[ModelCapability::Conversation]);
        let draft = CapabilityModelDraft {
            public_name: current.current.public_name.clone(),
            upstream_model_name: current.current.upstream_model_name.clone(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: current.current.capabilities.clone(),
            default_image_tool_model_id: None,
        };
        assert_eq!(
            current.plan_update(3, 104, 2, draft.clone()).unwrap(),
            CapabilityModelMutationPlan::Noop
        );
        let mut changed = draft;
        changed.capabilities = capabilities(&[
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]);
        let plan = current.plan_update(3, 104, 2, changed).unwrap();
        assert!(matches!(
            plan,
            CapabilityModelMutationPlan::AppendVersion {
                new_revision: 4,
                version: CapabilityModelVersion { id: 104, .. },
                ..
            }
        ));
        let mut forged = plan;
        let CapabilityModelMutationPlan::AppendVersion { version, .. } = &mut forged else {
            unreachable!()
        };
        version.provider_id = 99;
        assert_eq!(
            current.validate_plan(&forged, 2),
            Err(CapabilityContractError::InvalidOwnership)
        );
    }

    #[test]
    fn default_tool_reference_requires_same_owner_but_not_direct_access() {
        let mut owner = model(3, 7, &[ModelCapability::Conversation]);
        owner.current.default_image_tool_model_id = Some(4);
        let mut tool = model(4, 7, &[ModelCapability::HostedImageTool]);
        tool.current.direct_access_enabled = false;
        assert!(
            owner
                .validate_default_image_tool_reference(Some(&tool))
                .is_ok()
        );
        assert!(tool.can_participate_as_hosted_image_tool());
        assert!(!tool.can_execute_direct(RequestOperation::Conversation));

        tool.current.public_name = "renamed-tool".into();
        tool.root.current_public_name = "renamed-tool".into();
        assert!(
            owner
                .validate_default_image_tool_reference(Some(&tool))
                .is_ok(),
            "stable ID references must survive a public rename"
        );

        let foreign = model(4, 8, &[ModelCapability::HostedImageTool]);
        assert_eq!(
            owner.validate_default_image_tool_reference(Some(&foreign)),
            Err(CapabilityContractError::InvalidDefaultToolOwner)
        );
        assert!(matches!(
            CapabilityModelDependencies {
                default_image_tool_referrer_model_ids: [3].into(),
                ..Default::default()
            }
            .validate_delete(),
            Err(CapabilityContractError::CurrentDependency)
        ));
    }

    #[test]
    fn billing_scenes_are_operation_specific_and_free_does_not_need_a_card() {
        assert!(
            RequestOperation::EXECUTION_ALL
                .into_iter()
                .all(|operation| {
                    ModelCapability::for_operation(operation).is_some()
                        && BillingScene::for_operation(operation).is_some()
                })
        );
        assert_eq!(
            BillingScene::for_operation(RequestOperation::ImageEdit),
            Some(BillingScene::ImageEdit)
        );
        assert_eq!(
            BillingScene::for_operation(RequestOperation::Conversation),
            Some(BillingScene::Conversation)
        );
        assert_eq!(
            ModelCapabilitySet::from_array([
                ModelCapability::Conversation,
                ModelCapability::ConversationImageOutput,
                ModelCapability::Embedding,
                ModelCapability::HostedImageTool,
            ])
            .billing_scenes()
            .collect::<Vec<_>>(),
            vec![
                BillingScene::Conversation,
                BillingScene::Embedding,
                BillingScene::HostedImageTool,
            ],
            "every executable scene has one profile and the image-output detail reuses Conversation",
        );
        let profile = VersionedModelBillingProfile {
            root: ModelBillingProfileRoot {
                id: 1,
                model_id: 3,
                scene: BillingScene::HostedImageTool,
                current_version_id: 2,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            current: ModelBillingProfileVersion {
                id: 2,
                profile_id: 1,
                model_id: 3,
                version_no: 1,
                mode: BillingMode::Free,
                rate_card_id: None,
                created_at: 1,
            },
        };
        assert!(profile.validate().is_ok());
        assert!(profile.is_dispatch_ready());
        let plan = profile
            .plan_update(
                0,
                3,
                2,
                ModelBillingProfileDraft {
                    mode: BillingMode::Metered,
                    rate_card_id: None,
                },
            )
            .unwrap();
        assert_eq!(
            plan,
            ModelBillingProfileMutationPlan::AppendVersion {
                expected_revision: 0,
                new_revision: 1,
                version: ModelBillingProfileVersion {
                    id: 3,
                    profile_id: 1,
                    model_id: 3,
                    version_no: 2,
                    mode: BillingMode::Metered,
                    rate_card_id: None,
                    created_at: 2,
                },
            }
        );
        assert!(profile.validate_plan(&plan, 2).is_ok());

        let ModelBillingProfileMutationPlan::AppendVersion { version, .. } = plan else {
            unreachable!()
        };
        let metered_without_card = VersionedModelBillingProfile {
            root: ModelBillingProfileRoot {
                current_version_id: version.id,
                revision: 1,
                updated_at: 2,
                ..profile.root
            },
            current: version,
        };
        assert!(metered_without_card.validate().is_ok());
        assert!(!metered_without_card.is_dispatch_ready());

        let mut forged = metered_without_card
            .plan_update(
                1,
                4,
                3,
                ModelBillingProfileDraft {
                    mode: BillingMode::Metered,
                    rate_card_id: Some(10),
                },
            )
            .unwrap();
        let ModelBillingProfileMutationPlan::AppendVersion { version, .. } = &mut forged else {
            unreachable!()
        };
        version.model_id = 99;
        assert_eq!(
            metered_without_card.validate_plan(&forged, 3),
            Err(CapabilityContractError::InvalidOwnership)
        );
    }

    #[test]
    fn duplicate_capabilities_fail_deserialization_instead_of_collapsing() {
        let error = serde_json::from_value::<ModelCapabilitySet>(serde_json::json!([
            "CONVERSATION",
            "CONVERSATION"
        ]))
        .unwrap_err();
        assert!(error.to_string().contains("duplicate"));
    }
    #[test]
    fn phase1_model_versions_use_real_ids_and_checked_root_revision() {
        let mut current = model(3, 7, &[ModelCapability::Conversation]);
        current.root.revision = i64::MAX;
        let draft = CapabilityModelDraft {
            public_name: current.current.public_name.clone(),
            upstream_model_name: current.current.upstream_model_name.clone(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: current.current.capabilities.clone(),
            default_image_tool_model_id: None,
        };
        assert_eq!(
            current
                .plan_update(i64::MAX, 104, 2, draft.clone())
                .unwrap(),
            CapabilityModelMutationPlan::Noop
        );
        let mut changed = draft;
        changed.public_name = "new-name".into();
        assert_eq!(
            current.plan_update(i64::MAX, 104, 2, changed),
            Err(CapabilityContractError::Overflow)
        );
        let value = serde_json::to_value(&current.current).unwrap();
        assert_eq!(value["id"], 103);
        assert!(value.get("version_no").is_none());
        current.current.id = 0;
        assert!(current.current.validate_content().is_err());
    }
}
